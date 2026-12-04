import { describe, expect, it } from 'vitest';
import { DEFAULT_PREFS, useAppStore } from './appStore';
import { getStrings } from '../i18n/strings';

describe('appStore & i18n', () => {
  it('initializes with Obsidian Esports theme & Arabic RTL defaults', () => {
    const state = useAppStore.getState();
    expect(state.prefs.theme).toBe('obsidian');
    expect(state.prefs.language).toBe('ar');
    expect(state.prefs.mic.aiDenoise).toBe(true);
    expect(state.prefs.stream.sharpen).toBeCloseTo(DEFAULT_PREFS.stream.sharpen);
  });

  it('provides localized Arabic and English strings', () => {
    expect(getStrings('ar').brand).toBe('WASD+ PRO');
    expect(getStrings('en').launchGaming).toContain('Gaming');
  });
});
