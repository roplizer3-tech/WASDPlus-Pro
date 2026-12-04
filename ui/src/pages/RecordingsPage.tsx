import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Film, FolderOpen, Image as ImageIcon, RefreshCw } from 'lucide-react';
import type { MediaFileItem } from '../types/wasd';

export function RecordingsPage() {
  const [items, setItems] = useState<MediaFileItem[]>([]);

  const load = async () => {
    try {
      const list = await invoke<MediaFileItem[]>('list_recordings');
      setItems(list);
    } catch {}
  };

  useEffect(() => {
    load();
  }, []);

  return (
    <div className="h-full flex flex-col p-6 gap-4 overflow-hidden">
      <div className="flex items-center justify-between">
        <div>
          <h2 className="text-xl font-bold flex items-center gap-2">
            <Film className="w-5 h-5 text-cyan-400" />
            التسجيلات ولقطات الشاشة (Zero-CPU Recordings)
          </h2>
          <p className="text-xs text-slate-400">تسجيلات MP4 ولقطات PNG المحفوظة في مجلد Videos/WASDPlusPro</p>
        </div>
        <div className="flex gap-2">
          <button
            onClick={() => invoke('open_recordings_folder')}
            className="px-3.5 py-2 rounded-xl text-xs font-bold bg-cyan-500/20 text-cyan-200 border border-cyan-500/30 flex items-center gap-1.5 cursor-pointer"
          >
            <FolderOpen className="w-4 h-4" />
            فتح المجلد
          </button>
          <button
            onClick={load}
            className="px-3 py-2 rounded-xl text-xs bg-white/5 hover:bg-white/10 border border-white/10 cursor-pointer"
          >
            <RefreshCw className="w-4 h-4" />
          </button>
        </div>
      </div>

      <div className="flex-1 overflow-y-auto grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-3 content-start">
        {items.length === 0 ? (
          <div className="col-span-full esports-card p-10 text-center text-sm text-slate-400">
            لا توجد تسجيلات بعد — اضغط "تسجيل MP4" أو F9 أثناء البث لالتقاط فيديوهات ولقطات فورية.
          </div>
        ) : (
          items.map((item) => (
            <div key={item.path} className="esports-card p-4 flex items-center gap-3">
              <div className="w-11 h-11 rounded-xl bg-white/5 flex items-center justify-center shrink-0">
                {item.isVideo ? (
                  <Film className="w-5 h-5 text-cyan-400" />
                ) : (
                  <ImageIcon className="w-5 h-5 text-emerald-400" />
                )}
              </div>
              <div className="min-w-0 flex-1">
                <div className="text-sm font-bold truncate">{item.name}</div>
                <div className="text-xs text-slate-400 font-mono">
                  {(item.sizeBytes / (1024 * 1024)).toFixed(2)} MB
                </div>
              </div>
            </div>
          ))
        )}
      </div>
    </div>
  );
}
