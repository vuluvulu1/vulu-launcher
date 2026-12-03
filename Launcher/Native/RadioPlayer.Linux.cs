#if VULU_LINUX
using System.Diagnostics;
using Avalonia.Threading;

namespace VuluLauncher.Native
{
    /// <summary>
    /// Linux radyo çalar: ffmpeg yayını (MP3, AAC, HLS, yerel dosya) ham sese çevirir, ses seviyesi burada uygulanır,
    /// pw-cat (PipeWire) çalar. Böylece kaydırıcı ve sessize alma anında etki eder, yayını yeniden açmak gerekmez.
    /// Windows sürümüyle aynı yüzey: Play, Stop, Volume, Muted, IsPlaying, Failed/Ended/StateChanged.
    /// </summary>
    internal sealed class RadioPlayer : IDisposable
    {
        private const int Rate = 48000, Channels = 2;

        private readonly object _lock = new();
        private Session? _session;
        private double _gain = 0.16;   // Volume 40 → 0.16 (kare eğri, Windows sürümüyle aynı)
        private volatile bool _muted;

        public event Action? Failed;
        public event Action? Ended;
        public event Action? StateChanged;

        public bool IsPlaying => _session is { Stopped: false };

        /// <summary>0–100; karesiyle uygulanır (40 → %16).</summary>
        public double Volume
        {
            get => Math.Sqrt(Volatile.Read(ref _gain)) * 100;
            set => Volatile.Write(ref _gain, Math.Pow(Math.Clamp(value, 0, 100) / 100, 2));
        }

        public bool Muted
        {
            get => _muted;
            set => _muted = value;
        }

        /// <summary>http(s) yayını ya da file:// yerel şarkı.</summary>
        public void Play(string url)
        {
            string input = url.StartsWith("file://", StringComparison.OrdinalIgnoreCase) ? new Uri(url).LocalPath : url;
            Session session;
            lock (_lock)
            {
                _session?.Kill();
                session = new Session(this, input);
                _session = session;
            }
            session.Start();
            StateChanged?.Invoke();
        }

        public void Stop()
        {
            lock (_lock)
            {
                _session?.Kill();
                _session = null;
            }
            StateChanged?.Invoke();
        }

        public void Dispose() => Stop();

        private void Raise(Session s, Action? evt)
        {
            Dispatcher.UIThread.Post(() =>
            {
                lock (_lock)
                {
                    if (_session != s) return;   // eski oturumun olayı: yeni şarkı çalarken düşür
                    _session = null;
                }
                evt?.Invoke();
                StateChanged?.Invoke();
            });
        }

        private sealed class Session(RadioPlayer owner, string input)
        {
            private Process? _decoder, _sink;
            public volatile bool Stopped;

            public void Start() => _ = Task.Run(Run);

            private async Task Run()
            {
                bool gotAudio = false;
                try
                {
                    _decoder = Process.Start(new ProcessStartInfo("ffmpeg")
                    {
                        ArgumentList = { "-hide_banner", "-loglevel", "error", "-nostdin",
                                         "-reconnect", "1", "-reconnect_streamed", "1", "-reconnect_delay_max", "5",
                                         "-i", input, "-vn", "-f", "s16le", "-ac", Channels.ToString(), "-ar", Rate.ToString(), "-" },
                        RedirectStandardOutput = true, RedirectStandardError = true, UseShellExecute = false, CreateNoWindow = true,
                    });
                    if (_decoder == null) throw new InvalidOperationException("ffmpeg");
                    _ = _decoder.StandardError.ReadToEndAsync();   // dolup ffmpeg'i kilitlemesin
                    _sink = Process.Start(new ProcessStartInfo("pw-cat")
                    {
                        ArgumentList = { "--playback", "--format", "s16", "--rate", Rate.ToString(), "--channels", Channels.ToString(),
                                         "--media-category", "Playback", "--media-role", "Music", "-P", "{ \"application.name\": \"vulu Launcher\" }", "-" },
                        RedirectStandardInput = true, UseShellExecute = false, CreateNoWindow = true,
                    });
                    if (_sink == null) throw new InvalidOperationException("pw-cat");

                    var src = _decoder.StandardOutput.BaseStream;
                    var dst = _sink.StandardInput.BaseStream;
                    var buf = new byte[8192];
                    int carry = 0;   // tek bayt kalırsa bir sonraki okumaya taşınır
                    while (!Stopped)
                    {
                        int n = await src.ReadAsync(buf.AsMemory(carry, buf.Length - carry));
                        if (n == 0) break;
                        if (!gotAudio) { gotAudio = true; Dispatcher.UIThread.Post(() => owner.StateChanged?.Invoke()); }
                        int total = carry + n, even = total & ~1;
                        Scale(buf.AsSpan(0, even), owner._muted ? 0 : Volatile.Read(ref owner._gain));
                        await dst.WriteAsync(buf.AsMemory(0, even));
                        carry = total - even;
                        if (carry == 1) buf[0] = buf[even];
                    }
                    if (Stopped) return;
                    await dst.FlushAsync();
                    _sink.StandardInput.Close();
                    await _decoder.WaitForExitAsync();
                    await _sink.WaitForExitAsync();
                    Stopped = true;
                    owner.Raise(this, _decoder.ExitCode == 0 && gotAudio ? owner.Ended : owner.Failed);
                }
                catch (Exception)
                {
                    if (Stopped) return;   // Stop() akışları kapattı
                    Kill();
                    owner.Raise(this, gotAudio ? owner.Ended : owner.Failed);
                }
            }

            private static void Scale(Span<byte> pcm, double gain)
            {
                if (gain >= 0.999) return;
                var samples = System.Runtime.InteropServices.MemoryMarshal.Cast<byte, short>(pcm);
                int g = (int)(gain * 65536);
                for (int i = 0; i < samples.Length; i++) samples[i] = (short)((samples[i] * g) >> 16);
            }

            public void Kill()
            {
                Stopped = true;
                foreach (var p in new[] { _decoder, _sink })
                {
                    try { if (p is { HasExited: false }) p.Kill(); } catch { }
                    try { p?.Dispose(); } catch { }
                }
            }
        }
    }
}
#endif
