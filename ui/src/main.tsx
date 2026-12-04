import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import './styles/theme.css';
import { App } from './App';
import { HudOverlayApp } from './overlay/HudOverlayApp';

const isOverlay = new URLSearchParams(window.location.search).get('overlay') === '1';

if (isOverlay) {
  document.documentElement.classList.add('overlay-mode');
  document.body.classList.add('overlay-mode');
}

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    {isOverlay ? <HudOverlayApp /> : <App />}
  </StrictMode>
);
