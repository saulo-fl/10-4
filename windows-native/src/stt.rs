//! Speech-to-text through whisper.cpp's `whisper-server`, run as a supervised child process.
//! If the engine crashes, 10-4 keeps running and restarts it. The child is tied to a Job
//! object, so it never outlives 10-4.
use crate::config::Config;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::JobObjects::*;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub struct Engine {
    cfg: Config,
    child: Mutex<Option<Child>>,
    job: HANDLE,
    ready: Mutex<bool>,
}

unsafe impl Send for Engine {}
unsafe impl Sync for Engine {}

impl Engine {
    pub fn new(cfg: Config) -> Arc<Engine> {
        let job = unsafe {
            let job = CreateJobObjectW(None, None).unwrap_or_default();
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let _ = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                std::mem::size_of_val(&info) as u32,
            );
            job
        };
        let e = Arc::new(Engine {
            cfg,
            child: Mutex::new(None),
            job,
            ready: Mutex::new(false),
        });
        let e2 = e.clone();
        std::thread::Builder::new()
            .name("engine-supervisor".into())
            .spawn(move || e2.supervise())
            .unwrap();
        e
    }

    fn addr(&self) -> SocketAddr {
        SocketAddr::from(([127, 0, 0, 1], self.cfg.server_port))
    }

    fn spawn(&self) -> Result<Child, String> {
        let exe = self.cfg.resolve(&self.cfg.whisper_server);
        let model = self.cfg.resolve(&self.cfg.model);
        if !exe.exists() {
            return Err(format!("whisper-server not found: {}", exe.display()));
        }
        if !model.exists() {
            return Err(format!("model not found: {}", model.display()));
        }
        let mut cmd = Command::new(&exe);
        cmd.args(["-m", &model.to_string_lossy()])
            .args(["-l", &self.cfg.language])
            .args(["-bs", &self.cfg.beam_size.to_string()])
            .args(["-t", &self.cfg.threads.to_string()])
            .args(["--host", "127.0.0.1", "--port", &self.cfg.server_port.to_string()])
            .current_dir(exe.parent().unwrap())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW);
        if !self.cfg.cuda_visible_devices.is_empty() {
            cmd.env("CUDA_DEVICE_ORDER", "PCI_BUS_ID");
            cmd.env("CUDA_VISIBLE_DEVICES", &self.cfg.cuda_visible_devices);
        }
        let child = cmd.spawn().map_err(|e| format!("spawn whisper-server: {e}"))?;
        unsafe {
            use std::os::windows::io::AsRawHandle;
            let _ = AssignProcessToJobObject(self.job, HANDLE(child.as_raw_handle()));
        }
        Ok(child)
    }

    fn supervise(&self) {
        let mut backoff = 1u64;
        loop {
            let t0 = Instant::now();
            match self.spawn() {
                Ok(child) => {
                    let pid = child.id();
                    *self.child.lock().unwrap() = Some(child);
                    crate::log!("engine: whisper-server started pid={pid}");
                    // wait until it answers HTTP (model loaded)
                    let mut up = false;
                    while t0.elapsed() < Duration::from_secs(180) {
                        if self.exited() {
                            break;
                        }
                        if self.ping() {
                            up = true;
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(250));
                    }
                    if up {
                        *self.ready.lock().unwrap() = true;
                        crate::log!("engine: ready in {:.1}s", t0.elapsed().as_secs_f32());
                        backoff = 1;
                        while !self.exited() {
                            std::thread::sleep(Duration::from_millis(500));
                        }
                    }
                    *self.ready.lock().unwrap() = false;
                    let code = self
                        .child
                        .lock()
                        .unwrap()
                        .as_mut()
                        .and_then(|c| c.try_wait().ok().flatten());
                    crate::log!(
                        "engine: whisper-server stopped (exit {:?}, up={up}); restarting",
                        code
                    );
                    if let Some(mut c) = self.child.lock().unwrap().take() {
                        let _ = c.kill();
                    }
                }
                Err(e) => crate::log!("engine: {e}"),
            }
            std::thread::sleep(Duration::from_secs(backoff));
            backoff = (backoff * 2).min(60);
        }
    }

    fn exited(&self) -> bool {
        match self.child.lock().unwrap().as_mut() {
            Some(c) => !matches!(c.try_wait(), Ok(None)),
            None => true,
        }
    }

    fn ping(&self) -> bool {
        TcpStream::connect_timeout(&self.addr(), Duration::from_millis(200)).is_ok()
    }

    pub fn is_ready(&self) -> bool {
        *self.ready.lock().unwrap()
    }

    /// Transcribe 16 kHz mono audio with an optional context prompt. Waits for the engine
    /// up to `wait` if it is (re)starting.
    pub fn transcribe(&self, audio: &[f32], prompt: &str, wait: Duration) -> Result<String, String> {
        let t0 = Instant::now();
        while !self.is_ready() {
            if t0.elapsed() > wait {
                return Err("engine not ready".into());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let wav = crate::audio::wav_bytes(audio);
        let boundary = "----tenfour7d1c";
        let mut body = Vec::with_capacity(wav.len() + 4096);
        for (k, v) in [
            ("prompt", prompt),
            ("language", self.cfg.language.as_str()),
            ("temperature", "0"),
            ("response_format", "json"),
        ] {
            write!(
                body,
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n"
            )
            .unwrap();
        }
        write!(
            body,
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"a.wav\"\r\nContent-Type: audio/wav\r\n\r\n"
        )
        .unwrap();
        body.extend_from_slice(&wav);
        write!(body, "\r\n--{boundary}--\r\n").unwrap();

        let mut s = TcpStream::connect_timeout(&self.addr(), Duration::from_secs(2))
            .map_err(|e| format!("connect: {e}"))?;
        s.set_read_timeout(Some(Duration::from_secs(300))).ok();
        let head = format!(
            "POST /inference HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: multipart/form-data; boundary={boundary}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        s.write_all(head.as_bytes()).map_err(|e| format!("send: {e}"))?;
        s.write_all(&body).map_err(|e| format!("send: {e}"))?;
        let mut resp = Vec::new();
        s.read_to_end(&mut resp).map_err(|e| format!("recv: {e}"))?;
        let resp = String::from_utf8_lossy(&resp);
        let (status, rest) = resp.split_once("\r\n").unwrap_or((&resp, ""));
        if !status.contains(" 200") {
            return Err(format!("engine answered: {status}"));
        }
        let json = rest.split_once("\r\n\r\n").map(|x| x.1).unwrap_or("");
        let v: serde_json::Value = serde_json::from_str(json.trim()).map_err(|e| format!("bad json: {e}"))?;
        Ok(v.get("text")
            .and_then(|t| t.as_str())
            .unwrap_or("")
            .trim()
            .to_string())
    }
}

/// Whisper's well-known "subtitle credits" hallucinations on silence or noise.
pub fn is_hallucination(text: &str) -> bool {
    let t: String = text
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect();
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    const KNOWN: &[&str] = &[
        "subtítulos realizados por la comunidad de amaraorg",
        "subtítulos por la comunidad de amaraorg",
        "gracias por ver el video",
        "gracias por ver",
        "suscríbete",
        "gracias",
        "thank you",
        "thanks for watching",
        "you",
    ];
    t.is_empty() || KNOWN.contains(&t.as_str())
}
