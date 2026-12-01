import { PackSelect } from '@/components/dialogs/PackFormControls';
import { useDialogCopy } from '@/components/dialogs/useDialogCopy';
import { PackArtwork, PauseIcon, PlayIcon, StopIcon } from '@/components/icons/PersianIcons';
import { WoolSurface } from '@/components/materials/WoolSurface';
import { formatDigits } from '@/lib/persian';
import { useSettingsStore } from '@/stores/settingsStore';
import { useTtsStore } from '@/stores/ttsStore';

const SPEED_OPTIONS = [0.8, 0.9, 1, 1.15, 1.3, 1.5];

export function TtsControlBar() {
  const copy = useDialogCopy();
  const playback = useTtsStore((s) => s.playback);
  const activeMessageId = useTtsStore((s) => s.activeMessageId);
  const speed = useTtsStore((s) => s.speed);
  const setSpeed = useTtsStore((s) => s.setSpeed);
  const pausePlayback = useTtsStore((s) => s.pausePlayback);
  const resumePlayback = useTtsStore((s) => s.resumePlayback);
  const stopPlayback = useTtsStore((s) => s.stopPlayback);
  const locale = useSettingsStore((s) => s.locale);
  const numerals = useSettingsStore((s) => s.numerals);
  const displayNumerals = locale === 'en' ? 'latin' : numerals;

  // Stay smoothly mounted across CPU sentence-synthesis gaps until streamComplete
  const isSynthesizingGap =
    playback.isSynthesizing ||
    (!playback.streamComplete &&
      activeMessageId !== null &&
      !playback.isPlaying &&
      !playback.isPaused);

  const shouldShow =
    playback.isPlaying ||
    playback.isPaused ||
    playback.queuedCount > 0 ||
    isSynthesizingGap;

  if (!shouldShow) return null;

  const pauseLabel = playback.isPaused
    ? copy('ادامهٔ پخش', 'Resume speech')
    : copy('مکث', 'Pause speech');
  const stopLabel = copy('توقف پخش', 'Stop speech');
  const speedOptions = SPEED_OPTIONS.includes(speed)
    ? SPEED_OPTIONS
    : [...SPEED_OPTIONS, speed].sort((a, b) => a - b);

  const statusLabel = playback.isPaused
    ? copy('خوانش متوقف است', 'Speech paused')
    : isSynthesizingGap
      ? copy('در حال تولید صوت جمله بعدی…', 'Synthesizing next sentence…')
      : copy('در حال خوانش', 'Reading aloud');

  const subtitle = isSynthesizingGap
    ? playback.currentSentence ||
      copy('در حال آماده‌سازی صوت جمله بعدی…', 'Synthesizing next sentence on CPU…')
    : playback.currentSentence || copy('آماده‌سازی جمله…', 'Preparing speech…');

  return (
    <div className="mx-auto w-full max-w-3xl shrink-0 px-2 pb-1 sm:px-4 sm:pb-2">
      <section
        aria-label={copy('پخش گفتار', 'Speech playback')}
        data-tts-synthesizing={isSynthesizingGap ? 'true' : undefined}
        className="fyby-floating-bar wool-host flex items-center gap-2 rounded-2xl px-2 py-1.5 sm:gap-3"
      >
        <WoolSurface />
        <span className="hidden shrink-0 sm:block">
          <PackArtwork
            name="voice"
            size={40}
            rounded="lg"
            aura={(playback.isPlaying && !playback.isPaused) || isSynthesizingGap}
          />
        </span>
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-x-2 text-xs font-semibold text-ink-primary">
            <span role="status" className="inline-flex items-center gap-1.5">
              {isSynthesizingGap && !playback.isPaused && (
                <span
                  aria-hidden="true"
                  className="fb-stream-dot h-1.5 w-1.5 rounded-full bg-turquoise-bright"
                />
              )}
              <span>{statusLabel}</span>
            </span>
            {playback.queuedCount > 0 && (
              <span className="fyby-tabular-nums text-ink-secondary">
                · {formatDigits(playback.queuedCount, displayNumerals)}{' '}
                {copy('در صف', 'queued')}
              </span>
            )}
          </div>
          <p dir="auto" className="bidi-auto truncate text-xs text-ink-secondary">
            {subtitle}
          </p>
        </div>
        <PackSelect
          dir="ltr"
          aria-label={copy('سرعت پخش', 'Playback speed')}
          value={speed}
          onChange={(event) => setSpeed(Number(event.target.value))}
          className="fyby-inset-well bidi-ltr-isolate fyby-tabular-nums h-10 max-w-20 rounded-lg px-1 text-xs font-semibold text-ink-primary"
        >
          {speedOptions.map((option) => (
            <option key={option} value={option}>
              {formatDigits(option === 1 ? '1.0' : option, displayNumerals)}×
            </option>
          ))}
        </PackSelect>
        <button
          type="button"
          aria-label={pauseLabel}
          title={pauseLabel}
          disabled={!playback.isPaused && isSynthesizingGap && !playback.isPlaying}
          onClick={() => void (playback.isPaused ? resumePlayback() : pausePlayback())}
          className="fyby-teal-btn grid size-10 shrink-0 place-items-center rounded-lg disabled:opacity-45"
        >
          {playback.isPaused ? <PlayIcon size={18} /> : <PauseIcon size={18} />}
        </button>
        <button
          type="button"
          aria-label={stopLabel}
          title={stopLabel}
          onClick={() => void stopPlayback()}
          className="fyby-velvet-btn grid size-10 shrink-0 place-items-center rounded-lg"
        >
          <StopIcon size={17} />
        </button>
      </section>
    </div>
  );
}
