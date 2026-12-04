import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import './styles/theme.css';
import { App } from './App';
import { HudOverlayApp } from './overlay/HudOverlayApp';

const isOverlay = new URLSearchParams(window.location.search).get('overlay') === '1';

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    {isOverlay ? <HudOverlayApp /> : <App />}
  </StrictMode>
);
