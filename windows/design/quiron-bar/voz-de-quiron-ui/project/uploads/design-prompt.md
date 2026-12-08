# Prompt para Claude (design) — rediseñar la barra de dictado de Quirón

> Copia todo lo de abajo (desde "Eres…") y pégalo en Claude. Adjunta también el
> archivo `siri-bar-mockup.html` (es el estado actual, para que parta de algo real).

---

Eres un diseñador de interfaces de primer nivel, experto en overlays de escritorio
modernos (estilo macOS / Siri / glassmorphism) y en animación con CSS/JS puro.

**Contexto.** Tengo un asistente de voz llamado **Quirón**. Cuando hablo por
push-to-talk, aparece una barrita flotante abajo-centro de la pantalla (siempre
visible, sobre todo lo demás) que muestra que me está escuchando y **a qué terminal
va a enviar** lo que dicto. El archivo HTML adjunto (`siri-bar-mockup.html`) es el
estado actual: funciona pero se ve básico. Quiero que lo hagas **precioso**.

**Objetivo.** Rediseña esta barra para que se vea moderna, elegante y "chula" —
nivel producto Apple. Translúcida, con profundidad, animaciones fluidas. Que dé
gusto verla aparecer.

**Elementos que DEBE conservar (funcionales, no quitar):**
1. **Waveform reactivo:** ~40 barras finas que reaccionan en tiempo real al volumen
   del micrófono mientras grabo. (En el mockup están simuladas con sinusoides+ruido.)
2. **Banner de destino:** una zona de texto que dice claramente **a dónde va mi
   dictado**, p. ej. `▶ Dictando a: ✳ Spanish greeting test`. El nombre del destino
   debe **parpadear 2-3 veces** al empezar a grabar para que lo note aunque esté en
   otra app a pantalla completa. Es lo más importante: que de un vistazo yo sepa el destino.
3. **Cuatro estados con color:** grabando (azul #3B82F6) → procesando (gris #6b7280)
   → enviado (verde #22c55e) → sin-destino/error (rojo #ef4444). En "enviado" un
   pulso/confirmación; en "sin destino" el banner debe avisar que no hay terminal.
4. **Compacta y abajo-centro**, tipo píldora. No debe estorbar.

**Restricciones técnicas (importantes para que sea implementable):**
- Entrégame **un solo archivo HTML autocontenido** (CSS y JS embebidos, **sin CDNs
  ni dependencias externas** — debe correr offline).
- Fondo **transparente** (la barra va a vivir en una ventana transparente always-on-top
  sobre el escritorio; el fondo oscuro del mockup es solo para visualizar).
- Animaciones solo con CSS/JS. Nada de imágenes pesadas ni fuentes externas (usa
  fuentes del sistema). Que sea ligero (se renderiza en un webview chico).
- Deja botones de preview para alternar los 4 estados y disparar el parpadeo (como
  en el mockup), para poder verlo sin micrófono.

**Entregable:** el archivo HTML final, y si puedes **2-3 variantes de estilo**
(p. ej. una más minimal, una más "glow/neón", una más cristal/glass) para que yo elija.
Explica brevemente las decisiones de diseño de cada una.
