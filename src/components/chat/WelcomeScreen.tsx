import mainLogo from '@/assets/brand/fyby-main.webp';
import mainLogoHd from '@/assets/brand/fyby-main-hd.webp';
import {
  type ArtworkIconName,
  CheckIcon,
  NeyWaveIcon,
  PackArtwork,
  ShamsehIcon,
} from '@/components/icons/PersianIcons';
import { getDict } from '@/lib/i18n';
import { isTauriRuntime } from '@/lib/tauri';
import { useChatStore } from '@/stores/chatStore';
import { useModelStore } from '@/stores/modelStore';
import { useSettingsStore } from '@/stores/settingsStore';
import { useTtsStore } from '@/stores/ttsStore';

const starterArtwork: ArtworkIconName[] = [
  'new-chat',
  'models',
  'search',
  'favorite',
];

export function WelcomeScreen() {
  const plain = useSettingsStore((s) => s.theme === 'plain');
  const locale = useSettingsStore((s) => s.locale);
  const useRemoteProvider = useSettingsStore((s) => s.useRemoteProvider);
  const remoteProvider = useSettingsStore((s) => s.remoteProvider);
  const setActiveModal = useSettingsStore((s) => s.setActiveModal);
  const openSettingsTab = useSettingsStore((s) => s.openSettingsTab);

  const sendMessage = useChatStore((s) => s.sendMessage);
  const sidecar = useModelStore((s) => s.sidecar);
  const profiles = useModelStore((s) => s.profiles);
  const ttsStatus = useTtsStore((s) => s.status);

  const dict = getDict(locale);
  const fa = locale === 'fa';
  const isDesktop = isTauriRuntime();

  const localReady = Boolean(sidecar?.running && sidecar.ready);
  const engineReady = useRemoteProvider || localReady;
  const binaryFound = sidecar?.binaryFound ?? false;
  const hasInstalledModel = profiles.length > 0;
  const hasInstalledVoice = Boolean(
    ttsStatus?.binaryFound && ttsStatus.voices.some((v) => v.installed),
  );

  const remoteSummary = [remoteProvider.label || 'Remote', remoteProvider.defaultModel]
    .filter(Boolean)
    .join(' · ');

  return (
    <section className="studio-welcome" aria-labelledby="welcome-wordmark">
      <div className="welcome-page">
        <h1 className="welcome-crest" id="welcome-wordmark">
          {plain ? (
            <>
              <PackArtwork name="app-mark" size={52} />
              <span>{fa ? 'فای بای فارسی' : 'FYBY Farsi'}</span>
            </>
          ) : (
            <img
              src={mainLogo}
              srcSet={`${mainLogo} 395w, ${mainLogoHd} 962w`}
              sizes="min(92vw, 62vh, 48rem)"
              data-brand-role="main"
              alt={fa ? 'فای بای فارسی' : 'FYBY Farsi'}
              fetchPriority="high"
              draggable={false}
            />
          )}
        </h1>

        <div className="welcome-library">
          <div className="welcome-tools">
            <h2>{fa ? 'آغاز گفت‌وگو' : 'Start a conversation'}</h2>

            <div className="welcome-shortcuts" id="fyby-setup-readiness">
              {useRemoteProvider ? (
                <button
                  type="button"
                  onClick={() => openSettingsTab('hardware')}
                  title={remoteSummary}
                >
                  <span
                    className="h-2 w-2 shrink-0 rounded-full bg-turquoise-bright"
                    aria-hidden="true"
                  />
                  <span>{remoteSummary}</span>
                </button>
              ) : !engineReady ? (
                <>
                  {isDesktop && !binaryFound && (
                    <button
                      type="button"
                      onClick={() => openSettingsTab('hardware')}
                      title={dict.binaryMissing}
                    >
                      <span
                        className="h-1.5 w-1.5 shrink-0 rounded-full bg-gold-bright"
                        aria-hidden="true"
                      />
                      <span>{fa ? 'نصب موتور محلی' : 'Install engine'}</span>
                    </button>
                  )}
                  <button
                    type="button"
                    onClick={() => setActiveModal('models')}
                    title={dict.loadModelPrompt}
                  >
                    <ShamsehIcon size={18} />
                    <span>
                      {hasInstalledModel
                        ? fa
                          ? 'بارگذاری مدل'
                          : 'Load model'
                        : fa
                          ? 'انتخاب مدل'
                          : 'Choose model'}
                    </span>
                  </button>
                </>
              ) : null}

              <button
                type="button"
                onClick={() => setActiveModal('voices')}
                title={dict.persianVoice}
              >
                {hasInstalledVoice ? (
                  <CheckIcon size={14} />
                ) : (
                  <NeyWaveIcon size={18} />
                )}
                <span>{fa ? 'گفتار فارسی' : 'Persian voice'}</span>
              </button>
            </div>
          </div>

          <div className="welcome-starters">
            {dict.starters.map((item, index) => (
              <button
                key={item.title}
                type="button"
                className="welcome-starter fine-stitch"
                title={item.prompt}
                onClick={() => void sendMessage(item.prompt)}
              >
                <PackArtwork
                  name={starterArtwork[index]}
                  size={48}
                  rounded="md"
                />
                <span className="starter-copy">
                  <strong>{item.title}</strong>
                  <span dir="auto">{item.prompt}</span>
                </span>
              </button>
            ))}
          </div>
        </div>
      </div>
    </section>
  );
}
