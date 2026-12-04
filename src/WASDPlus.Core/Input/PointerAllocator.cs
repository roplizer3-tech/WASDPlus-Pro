namespace WASDPlus.Core.Input;

/// <summary>
/// Allocates deterministic Android touch pointer IDs (1..10) so simultaneous
/// multi-touch gestures (WASD + Aim + Fire + Scope + FreeLook) never collide or leak.
/// </summary>
public sealed class PointerAllocator
{
    private readonly long[] _pool = [1L, 2L, 3L, 4L, 5L, 6L, 7L, 8L, 9L, 10L];
    private readonly Dictionary<string, long> _active = new(StringComparer.Ordinal);
    private readonly object _lock = new();

    public long? Acquire(string tag)
    {
        lock (_lock)
        {
            if (_active.TryGetValue(tag, out var existing))
                return existing;

            foreach (var id in _pool)
            {
                if (!_active.ContainsValue(id))
                {
                    _active[tag] = id;
                    return id;
                }
            }
            return null;
        }
    }

    public long? Get(string tag)
    {
        lock (_lock)
        {
            return _active.TryGetValue(tag, out var id) ? id : null;
        }
    }

    public long? Release(string tag)
    {
        lock (_lock)
        {
            if (_active.Remove(tag, out var id))
                return id;
            return null;
        }
    }

    public IReadOnlyList<(string Tag, long PointerId)> ReleaseAll()
    {
        lock (_lock)
        {
            var list = new List<(string, long)>(_active.Count);
            foreach (var kv in _active)
                list.Add((kv.Key, kv.Value));
            _active.Clear();
            return list;
        }
    }
}
