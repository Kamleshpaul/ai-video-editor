// Copy buttons, the hero's pause button, and style pictures that play under the pointer.
const calm = matchMedia('(prefers-reduced-motion: reduce)').matches;
for (const button of document.querySelectorAll('.copy')) {
  button.addEventListener('click', async () => {
    const words = button.parentElement.querySelector('pre');
    try {
      await navigator.clipboard.writeText(words.textContent.trim());
      button.textContent = 'Copied';
    } catch {
      getSelection().selectAllChildren(words);
      button.textContent = 'Selected';
    }
    setTimeout(() => { button.textContent = 'Copy prompt'; }, 1800);
  });
}
const PLAY = '<svg viewBox="0 0 14 14" aria-hidden="true"><path d="M3 1.5v11l9-5.5z"/></svg>';
const PAUSE = '<svg viewBox="0 0 14 14" aria-hidden="true"><path d="M2.5 1.5h3v11h-3zM8.500 1.500h3v11h-3z"/></svg>';
for (const reel of document.querySelectorAll('.reel')) {
  const video = reel.querySelector('video');
  const button = reel.querySelector('button');
  const show = () => {
    button.innerHTML = video.paused ? PLAY : PAUSE;
    button.setAttribute('aria-label', video.paused ? 'Play the reel' : 'Pause the reel');
  };
  video.addEventListener('play', show);
  video.addEventListener('pause', show);
  button.addEventListener('click', () => (video.paused ? video.play().catch(show) : video.pause()));
  if (!calm) video.play().catch(show);
  show();
}
for (const link of document.querySelectorAll('.style-link')) {
  const video = link.querySelector('video');
  const play = () => { if (!calm) video.play().catch(() => {}); };
  const rest = () => { video.pause(); video.currentTime = 0; video.load(); };
  link.addEventListener('pointerenter', play);
  link.addEventListener('focus', play);
  link.addEventListener('pointerleave', rest);
  link.addEventListener('blur', rest);
}
// One example at a time makes a sound.
const lessons = [...document.querySelectorAll('.lesson > video')];
for (const video of lessons) video.addEventListener('play', () => lessons.forEach(v => v !== video && v.pause()));
