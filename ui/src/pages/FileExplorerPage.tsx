import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { ArrowUp, Download, File, Folder, FolderOpen, RefreshCw, Trash2, Upload } from 'lucide-react';
import { useAppStore } from '../stores/appStore';
import type { AndroidFileEntry } from '../types/wasd';

export function FileExplorerPage() {
  const { selectedSerial, devices, showToast } = useAppStore();
  const serial = selectedSerial ?? devices[0]?.serial ?? null;

  const [cwd, setCwd] = useState('/sdcard');
  const [entries, setEntries] = useState<AndroidFileEntry[]>([]);
  const [loading, setLoading] = useState(false);

  const loadDir = async (dir = cwd) => {
    if (!serial) return;
    setLoading(true);
    try {
      const items = await invoke<AndroidFileEntry[]>('list_files', { serial, remoteDir: dir });
      setEntries(items);
      setCwd(dir);
    } catch (e) {
      showToast(String(e));
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    loadDir('/sdcard');
  }, [serial]);

  const goUp = () => {
    if (cwd === '/' || cwd === '/sdcard') return;
    const parts = cwd.split('/').filter(Boolean);
    parts.pop();
    loadDir('/' + parts.join('/'));
  };

  const handleDropFiles = async (e: React.DragEvent) => {
    e.preventDefault();
    if (!serial) return;
    for (const file of Array.from(e.dataTransfer.files)) {
      const localPath = (file as File & { path?: string }).path;
      if (!localPath) continue;
      if (file.name.toLowerCase().endsWith('.apk')) {
        await invoke<string>('install_apk', { serial, path: localPath }).then(showToast).catch((err) => showToast(String(err)));
      } else {
        await invoke('push_file', { serial, localPath, remotePath: `${cwd}/${file.name}` }).catch((err) => showToast(String(err)));
      }
    }
    loadDir(cwd);
  };

  return (
    <div
      className="h-full flex flex-col p-6 gap-4 overflow-hidden"
      onDragOver={(e) => e.preventDefault()}
      onDrop={handleDropFiles}
    >
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h2 className="text-xl font-bold flex items-center gap-2">
            <FolderOpen className="w-5 h-5 text-cyan-400" />
            مستعرض ملفات الهاتف وتثبيت APK (File Manager)
          </h2>
          <p className="text-xs text-slate-400">اسحب أي ملف لإرساله للمجلد الحالي أو اسحب ملف APK لتثبيته فوراً</p>
        </div>

        <div className="flex items-center gap-2">
          <button onClick={goUp} className="px-3 py-2 rounded-xl text-xs bg-white/5 hover:bg-white/10 border border-white/10 flex items-center gap-1 cursor-pointer">
            <ArrowUp className="w-3.5 h-3.5" />
            للأعلى
          </button>
          <button onClick={() => loadDir('/sdcard/Download')} className="px-3 py-2 rounded-xl text-xs bg-white/5 hover:bg-white/10 border border-white/10 cursor-pointer">
            Downloads
          </button>
          <button onClick={() => loadDir('/sdcard/DCIM')} className="px-3 py-2 rounded-xl text-xs bg-white/5 hover:bg-white/10 border border-white/10 cursor-pointer">
            DCIM
          </button>
          <button onClick={() => loadDir(cwd)} className="px-3 py-2 rounded-xl text-xs bg-white/5 hover:bg-white/10 border border-white/10 flex items-center gap-1 cursor-pointer">
            <RefreshCw className={`w-3.5 h-3.5 ${loading ? 'animate-spin' : ''}`} />
          </button>
        </div>
      </div>

      <div className="px-3 py-2 rounded-xl bg-black/40 border border-white/10 font-mono text-xs text-cyan-300 flex items-center justify-between">
        <span>{cwd}</span>
        <span className="text-slate-500 inline-flex items-center gap-1">
          <Upload className="w-3.5 h-3.5" /> Drag & Drop Ready
        </span>
      </div>

      <div className="flex-1 overflow-y-auto esports-card p-2 divide-y divide-white/5">
        {entries.map((item) => (
          <div key={item.path} className="flex items-center justify-between px-3 py-2.5 hover:bg-white/5 rounded-lg">
            <button
              onClick={() => item.isDir && loadDir(item.path)}
              className="flex items-center gap-3 text-start flex-1 cursor-pointer"
            >
              {item.isDir ? (
                <Folder className="w-4 h-4 text-amber-400 shrink-0" />
              ) : (
                <File className="w-4 h-4 text-slate-400 shrink-0" />
              )}
              <span className="text-sm font-medium">{item.name}</span>
            </button>
            <div className="flex items-center gap-3 text-xs text-slate-400">
              <span className="font-mono">{item.isDir ? 'DIR' : `${(item.size / 1024).toFixed(1)} KB`}</span>
              {!item.isDir && (
                <button
                  onClick={async () => {
                    if (!serial) return;
                    const dest = `${item.name}`;
                    const savedPath = await invoke<string>('pull_file', { serial, remotePath: item.path, localPath: dest }).catch(() => '');
                    if (savedPath) showToast(`Pulled → ${savedPath}`);
                  }}
                  className="p-1.5 rounded-lg hover:bg-cyan-500/20 text-cyan-300 cursor-pointer"
                  title="Download"
                >
                  <Download className="w-3.5 h-3.5" />
                </button>
              )}
              <button
                onClick={async () => {
                  if (!serial) return;
                  await invoke('delete_file', { serial, remotePath: item.path });
                  loadDir(cwd);
                }}
                className="p-1.5 rounded-lg hover:bg-rose-500/20 text-rose-400 cursor-pointer"
                title="Delete"
              >
                <Trash2 className="w-3.5 h-3.5" />
              </button>
            </div>
          </div>
        ))}
      </div>
    </div>
  );
}
