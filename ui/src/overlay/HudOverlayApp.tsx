import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type { KeyNode, KeyNodeType, OverlaySyncPayload } from '../types/wasd';

export function HudOverlayApp() {
  const [sync, setSync] = useState<OverlaySyncPayload | null>(null);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [draggingId, setDraggingId] = useState<string | null>(null);
  const [awaitingKey, setAwaitingKey] = useState(false);

  useEffect(() => {
    document.body.classList.add('overlay-mode');
    const unlisten = listen<OverlaySyncPayload>('overlay-sync', (ev) => {
      setSync(ev.payload);
    });
    return () => {
      document.body.classList.remove('overlay-mode');
      unlisten.then((fn) => fn());
    };
  }, []);

  useEffect(() => {
    if (!sync?.editMode || !awaitingKey || !selectedId || !sync.profile) return;
    const applyBinding = (code: string) => {
      const updated = {
        ...sync.profile!,
        nodes: sync.profile!.nodes.map((n) => (n.id === selectedId ? { ...n, triggerKey: code } : n)),
      };
      setSync({ ...sync, profile: updated });
      setAwaitingKey(false);
    };
    const onKey = (e: KeyboardEvent) => {
      e.preventDefault();
      applyBinding(e.code);
    };
    const onMouse = (e: MouseEvent) => {
      e.preventDefault();
      e.stopPropagation();
      const map: Record<number, string> = {
        0: 'MouseLeft',
        1: 'MouseMiddle',
        2: 'MouseRight',
        3: 'Mouse4',
        4: 'Mouse5',
      };
      if (map[e.button]) applyBinding(map[e.button]);
    };
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      applyBinding(e.deltaY < 0 ? 'WheelUp' : 'WheelDown');
    };
    window.addEventListener('keydown', onKey);
    window.addEventListener('mousedown', onMouse, true);
    window.addEventListener('wheel', onWheel, { passive: false });
    return () => {
      window.removeEventListener('keydown', onKey);
      window.removeEventListener('mousedown', onMouse, true);
      window.removeEventListener('wheel', onWheel);
    };
  }, [sync, awaitingKey, selectedId]);

  if (!sync || !sync.visible) return null;

  const dpr = window.devicePixelRatio || 1;
  const vx = sync.videoRect[0] / dpr;
  const vy = sync.videoRect[1] / dpr;
  const vw = Math.max(64, sync.videoRect[2] / dpr);
  const vh = Math.max(64, sync.videoRect[3] / dpr);

  const profile = sync.profile;
  const activeNodes = (profile?.nodes ?? []).filter(
    (n) =>
      n.scene.toLowerCase() === sync.activeScene.toLowerCase() || n.scene.toLowerCase() === 'global'
  );

  const selectedNode = activeNodes.find((n) => n.id === selectedId) ?? null;

  const updateNode = (id: string, patch: Partial<KeyNode>) => {
    if (!profile) return;
    const updated = {
      ...profile,
      nodes: profile.nodes.map((n) => (n.id === id ? { ...n, ...patch } : n)),
    };
    setSync({ ...sync, profile: updated });
  };

  const addNode = (type: KeyNodeType, label: string, triggerKey: string) => {
    if (!profile) return;
    const id = `k_${Date.now().toString(36)}`;
    const next: KeyNode = {
      id,
      label,
      type,
      triggerKey,
      x: 0.5,
      y: 0.5,
      radius: type === 'wasd' ? 0.095 : 0.04,
      scene: profile.activeScene,
      rapidFireHz: 12,
      macroSteps: type === 'macro' ? [{ x: 0.86, y: 0.72, delayMs: 0, holdMs: 60 }] : [],
    };
    setSync({ ...sync, profile: { ...profile, nodes: [...profile.nodes, next] } });
    setSelectedId(id);
  };

  const resetToDefault = async () => {
    if (!profile) return;
    try {
      const updated = await invoke<KeymapProfile[]>('reset_profile_to_default', { profileId: profile.id });
      const match = updated.find((p) => p.id === profile.id) ?? null;
      setSync({ ...sync, profile: match });
      setSelectedId(null);
    } catch {}
  };

  const saveAndCloseEditor = async () => {
    if (profile) {
      const all = await invoke<KeymapProfile[]>('load_profiles');
      const next = all.map((p) => (p.id === profile.id ? profile : p));
      await invoke('save_profiles', { profiles: next });
    }
    await invoke('set_overlay_edit_mode', { editing: false });
  };

  const onMouseMove = (e: React.MouseEvent) => {
    if (!sync.editMode || !draggingId) return;
    const nx = Math.max(0.02, Math.min(0.98, (e.clientX - vx) / vw));
    const ny = Math.max(0.02, Math.min(0.98, (e.clientY - vy) / vh));
    updateNode(draggingId, { x: nx, y: ny });
  };

  return (
    <div
      className="fixed inset-0 overflow-hidden"
      onMouseMove={onMouseMove}
      onMouseUp={() => setDraggingId(null)}
    >
      {/* Aim + Recoil Status Top Pill */}
      <div className="absolute top-3 left-1/2 -translate-x-1/2 px-3.5 py-1 rounded-full bg-slate-950/80 border border-cyan-400/40 backdrop-blur flex items-center gap-2.5 pointer-events-none">
        <span
          className={`w-2 h-2 rounded-full ${
            sync.aimLocked ? 'bg-emerald-400 shadow-[0_0_8px_#00e676]' : 'bg-slate-400'
          }`}
        />
        <span className="text-[11px] font-semibold text-slate-200">
          {sync.aimLocked ? 'Aim Locked (Ctrl)' : 'Press Ctrl to lock aim'}
        </span>
        <span className="h-3 w-px bg-white/20" />
        <span
          className={`text-[10px] font-mono font-bold px-1.5 py-0.5 rounded ${
            sync.prefs.mouse.recoilEnabled
              ? 'bg-amber-500/20 text-amber-300 border border-amber-400/30'
              : 'text-slate-400'
          }`}
        >
          Recoil: {sync.prefs.mouse.recoilEnabled ? `${(sync.prefs.mouse.recoilScopeY ?? sync.prefs.mouse.recoilAssist).toFixed(1)}` : 'OFF'} [F6]
        </span>
        <span className="text-[10px] font-mono text-cyan-300">{sync.activeScene}</span>
      </div>

      {/* Custom Crosshair */}
      {sync.aimLocked && sync.prefs.crosshair.enabled && !sync.editMode && (
        <div className="absolute inset-0 flex items-center justify-center pointer-events-none">
          {sync.prefs.crosshair.style === 'dot' && (
            <div
              className="rounded-full"
              style={{
                width: Math.max(4, sync.prefs.crosshair.size / 3),
                height: Math.max(4, sync.prefs.crosshair.size / 3),
                background: sync.prefs.crosshair.color,
              }}
            />
          )}
          {sync.prefs.crosshair.style === 'circle' && (
            <div
              className="rounded-full border-2"
              style={{
                width: sync.prefs.crosshair.size,
                height: sync.prefs.crosshair.size,
                borderColor: sync.prefs.crosshair.color,
              }}
            />
          )}
          {sync.prefs.crosshair.style === 'cross' && (
            <svg width={sync.prefs.crosshair.size} height={sync.prefs.crosshair.size} viewBox="0 0 24 24">
              <line x1="12" y1="2" x2="12" y2="8" stroke={sync.prefs.crosshair.color} strokeWidth="2" />
              <line x1="12" y1="16" x2="12" y2="22" stroke={sync.prefs.crosshair.color} strokeWidth="2" />
              <line x1="2" y1="12" x2="8" y2="12" stroke={sync.prefs.crosshair.color} strokeWidth="2" />
              <line x1="16" y1="12" x2="22" y2="12" stroke={sync.prefs.crosshair.color} strokeWidth="2" />
              <circle cx="12" cy="12" r="1.5" fill="#00E676" />
            </svg>
          )}
        </div>
      )}

      {/* Keymap Overlay Badges */}
      {(sync.showKeys || sync.editMode) &&
        activeNodes.map((node) => {
          const cx = vx + node.x * vw;
          const cy = vy + node.y * vh;
          const isSel = sync.editMode && selectedId === node.id;

          if (node.type === 'wasd') {
            const r = Math.max(36, node.radius * vw);
            return (
              <div
                key={node.id}
                onMouseDown={(e) => {
                  if (!sync.editMode) return;
                  e.stopPropagation();
                  setSelectedId(node.id);
                  setDraggingId(node.id);
                }}
                style={{
                  left: cx - r,
                  top: cy - r,
                  width: r * 2,
                  height: r * 2,
                  opacity: sync.editMode ? 0.95 : sync.prefs.overlayOpacity,
                }}
                className={`absolute rounded-full border-2 flex items-center justify-center text-[11px] font-black text-white text-center bg-cyan-500/15 ${
                  isSel ? 'border-yellow-400 cursor-move' : 'border-cyan-400/80'
                }`}
              >
                W<br />A + D<br />S
              </div>
            );
          }

          return (
            <div
              key={node.id}
              onMouseDown={(e) => {
                if (!sync.editMode) return;
                e.stopPropagation();
                setSelectedId(node.id);
                setDraggingId(node.id);
              }}
              style={{
                left: cx,
                top: cy,
                transform: 'translate(-50%, -50%)',
                opacity: sync.editMode ? 1 : sync.prefs.overlayOpacity,
              }}
              className={`absolute px-2.5 py-1 rounded-full text-[11px] font-bold text-white bg-slate-950/80 border shadow ${
                isSel
                  ? 'border-yellow-400 cursor-move'
                  : node.type === 'fire'
                  ? 'border-rose-400'
                  : node.type === 'aim'
                  ? 'border-emerald-400'
                  : 'border-cyan-400/80'
              }`}
            >
              {shortKey(node.triggerKey)}
              {sync.editMode ? ` · ${node.label}` : ''}
            </div>
          );
        })}

      {/* Figma-Style Keymap Studio Floating Dock */}
      {sync.editMode && (
        <div className="absolute bottom-4 left-1/2 -translate-x-1/2 px-4 py-2.5 rounded-2xl bg-slate-950/95 border border-cyan-400/60 backdrop-blur-xl flex flex-wrap items-center gap-2 shadow-2xl">
          <button onClick={() => addNode('wasd', 'WASD', 'KeyW')} className="px-2 py-1.5 rounded-lg text-xs font-semibold bg-white/10 hover:bg-white/20 cursor-pointer">
            + WASD
          </button>
          <button onClick={() => addNode('aim', 'Aim', 'ControlLeft')} className="px-2 py-1.5 rounded-lg text-xs font-semibold bg-emerald-500/20 text-emerald-200 hover:bg-emerald-500/30 cursor-pointer">
            + Aim
          </button>
          <button onClick={() => addNode('fire', 'Fire', 'MouseLeft')} className="px-2 py-1.5 rounded-lg text-xs font-semibold bg-rose-500/20 text-rose-200 hover:bg-rose-500/30 cursor-pointer">
            + Fire
          </button>
          <button onClick={() => addNode('scope', 'Scope', 'MouseRight')} className="px-2 py-1.5 rounded-lg text-xs font-semibold bg-white/10 hover:bg-white/20 cursor-pointer">
            + Scope
          </button>
          <button onClick={() => addNode('tap', 'Tap', 'KeyG')} className="px-2 py-1.5 rounded-lg text-xs font-semibold bg-white/10 hover:bg-white/20 cursor-pointer">
            + Tap
          </button>
          <button onClick={() => addNode('freeLook', 'Eye', 'AltLeft')} className="px-2 py-1.5 rounded-lg text-xs font-semibold bg-white/10 hover:bg-white/20 cursor-pointer">
            + Eye
          </button>
          <button onClick={() => addNode('rapidFire', 'Rapid', 'KeyH')} className="px-2 py-1.5 rounded-lg text-xs font-semibold bg-white/10 hover:bg-white/20 cursor-pointer">
            + RapidFire
          </button>
          <button onClick={() => addNode('swipe', 'Swipe', 'Mouse4')} className="px-2 py-1.5 rounded-lg text-xs font-semibold bg-white/10 hover:bg-white/20 cursor-pointer">
            + Swipe
          </button>
          <button onClick={() => addNode('mobaSkill', 'Skill', 'KeyT')} className="px-2 py-1.5 rounded-lg text-xs font-semibold bg-white/10 hover:bg-white/20 cursor-pointer">
            + MOBA
          </button>
          <button onClick={() => addNode('macro', 'Macro', 'KeyM')} className="px-2 py-1.5 rounded-lg text-xs font-semibold bg-white/10 hover:bg-white/20 cursor-pointer">
            + Macro
          </button>
          {selectedNode && (
            <>
              <div className="h-5 w-px bg-white/20 mx-1" />
              <input
                value={selectedNode.label}
                onChange={(e) => updateNode(selectedNode.id, { label: e.target.value })}
                className="w-20 px-2 py-1 rounded bg-white/10 text-[11px] text-white border border-white/15"
                title="Button Label"
              />
              <select
                value={selectedNode.scene}
                onChange={(e) => updateNode(selectedNode.id, { scene: e.target.value })}
                className="px-1.5 py-1 rounded bg-slate-900 text-[11px] text-slate-200 border border-white/15"
                title="Scene"
              >
                <option value="Global">Global</option>
                <option value="Combat">Combat</option>
                <option value="Vehicle">Vehicle</option>
                <option value="Loot">Loot</option>
              </select>
              <label className="text-[11px] text-cyan-200 flex items-center gap-1 cursor-pointer" title="Unlock cursor while open (Bag/Map)">
                <input
                  type="checkbox"
                  checked={!!selectedNode.unlockCursor}
                  onChange={(e) => updateNode(selectedNode.id, { unlockCursor: e.target.checked })}
                />
                Smart Unlock
              </label>
              <label className="text-[11px] text-slate-300 flex items-center gap-1.5">
                Size
                <input
                  type="range"
                  min={0.03}
                  max={0.18}
                  step={0.005}
                  value={selectedNode.radius}
                  onChange={(e) => updateNode(selectedNode.id, { radius: Number(e.target.value) })}
                  className="w-16"
                />
              </label>
              <button
                onClick={() => setAwaitingKey(true)}
                className="px-2.5 py-1.5 rounded-lg text-xs font-bold bg-amber-500/20 text-amber-300 border border-amber-400/40 cursor-pointer"
              >
                {awaitingKey ? 'Press Key or Mouse...' : `Rebind [${shortKey(selectedNode.triggerKey)}]`}
              </button>
              <button
                onClick={() => {
                  if (!profile) return;
                  setSync({ ...sync, profile: { ...profile, nodes: profile.nodes.filter((n) => n.id !== selectedNode.id) } });
                  setSelectedId(null);
                }}
                className="px-2.5 py-1.5 rounded-lg text-xs font-bold bg-rose-500/20 text-rose-300 cursor-pointer"
              >
                Delete
              </button>
            </>
          )}
          <div className="h-5 w-px bg-white/20 mx-1" />
          <button
            onClick={resetToDefault}
            className="px-2.5 py-1.5 rounded-lg text-xs font-semibold bg-white/10 hover:bg-white/20 text-slate-200 cursor-pointer"
          >
            Reset Default
          </button>
          <button
            onClick={saveAndCloseEditor}
            className="px-4 py-1.5 rounded-lg text-xs font-bold bg-cyan-400 text-slate-950 cursor-pointer"
          >
            Done & Save
          </button>
        </div>
      )}
    </div>
  );
}

function shortKey(k: string): string {
  const map: Record<string, string> = {
    MouseLeft: 'LMB',
    MouseRight: 'RMB',
    MouseMiddle: 'MMB',
    Mouse4: 'M4',
    Mouse5: 'M5',
    WheelUp: 'WH+',
    WheelDown: 'WH-',
    ControlLeft: 'CTRL',
    AltLeft: 'ALT',
    ShiftLeft: 'SHIFT',
    Space: 'SPC',
    Tab: 'TAB',
    CapsLock: 'CAPS',
    BracketLeft: '[',
    BracketRight: ']',
  };
  if (map[k]) return map[k];
  return k.replace(/^Key/, '').replace(/^Digit/, '').toUpperCase().slice(0, 5);
}

import type { KeymapProfile } from '../types/wasd';
