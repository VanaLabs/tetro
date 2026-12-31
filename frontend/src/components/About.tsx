'use client';
import { TetroLiveBrand } from '@/components/tetro/TetroBrand';
import { Segmented } from '@/components/tetro/SettingRow';
import { useEffect, useRef, useState, type MouseEvent } from 'react';
import { ArrowUpRight, MessageSquare, RefreshCw } from 'lucide-react';
import { getVersion } from '@tauri-apps/api/app';
import { invoke } from '@tauri-apps/api/core';
import { toast } from 'sonner';
import { useUpdateCheckContext } from './UpdateCheckProvider';
import { reflowLicenseText } from '@/lib/license-text';
import { DiagnosticsSetting } from './tetro/DiagnosticsSetting';
import { feedbackUrl } from '@/lib/feedback';

const PRIVACY: [string, string][] = [
  ['Saved on this device', 'Tetro saves recordings, transcripts, summaries and templates on this device. A folder you choose may be synced by another app.'],
  ['Transcription', 'The built-in transcription models process audio on this device.'],
  ['Writing summaries', 'Built-in models stay on this device. A connected provider receives transcript text, template instructions and your names-and-terms hints. The selected summary model also handles automatic meeting names and speaker labels when you use those features. Ollama stays here when its address is local; a remote address sends text to that server.'],
  ['Connections', 'Model downloads and connected providers use the internet. Tetro checks GitHub for new versions. Updates download and install only when you choose. Tetro does not require an account.'],
  ['Trash', 'Removed meetings and selected parts can be restored from Trash. They keep taking up space until you delete them permanently.'],
];

function openLink(event: MouseEvent<HTMLAnchorElement>, name: string) {
  event.preventDefault();
  void invoke('open_external_url', { url: event.currentTarget.href }).catch(() => toast.error(`Could not open ${name}.`));
}

function Credits() {
  return (
    <footer className="tetro-about-credits">
      <a href="https://vanalabs.co" onClick={event => openLink(event, 'Vana Labs')}>
        <span className="tetro-vana-logo" aria-hidden="true" />
        <span>
          <strong>Vana Labs</strong>
          <span className="tetro-vana-url">vanalabs.co <ArrowUpRight size={13} aria-hidden="true" /></span>
        </span>
      </a>
      <button type="button" className="tetro-sponsor" aria-label="Sponsored by Sentry"
        onClick={() => void invoke('open_external_url', { url: 'https://sentry.io/for/open-source/' }).catch(() => toast.error('Could not open Sentry.'))}>
        Sponsored by
        <span aria-hidden="true" />
      </button>
    </footer>
  );
}

export function About() {
  const { isChecking, checkForUpdates, updateInfo, showUpdateDialog } = useUpdateCheckContext();
  const [version, setVersion] = useState('');
  const [tab, setTab] = useState<'about' | 'privacy' | 'licenses'>('about');
  const [licenses, setLicenses] = useState('');
  const [openingFeedback, setOpeningFeedback] = useState(false);
  const feedbackPending = useRef(false);
  const openFeedback = async () => {
    if (feedbackPending.current) return;
    feedbackPending.current = true;
    setOpeningFeedback(true);
    try {
      await invoke('open_external_url', { url: feedbackUrl(version) });
    } catch {
      toast.error('Could not open GitHub. Please try again.');
    } finally {
      feedbackPending.current = false;
      setOpeningFeedback(false);
    }
  };
  useEffect(() => { getVersion().then(setVersion).catch(() => setVersion('unavailable')); }, []);
  useEffect(() => { if (tab === 'licenses' && !licenses) void fetch('/tetro/licenses.txt').then(r => { if (!r.ok) throw new Error(); return r.text(); }).then(setLicenses).catch(() => setLicenses('Could not load the license notices. Close and reopen this window to try again.')); }, [tab, licenses]);
  return (
    <div className="tetro-about" data-page={tab}>
      <Segmented label="About Tetro" value={tab} onChange={setTab} options={[
        { value: 'about', label: 'About' },
        { value: 'privacy', label: 'Privacy' },
        { value: 'licenses', label: 'Licenses' },
      ]} />
      <div className="tetro-about-body" role="tabpanel" key={tab}
        aria-label={tab === 'about' ? 'About' : tab === 'privacy' ? 'Privacy' : 'Licenses'}>
        {tab === 'about' ? (
          <div className="tetro-about-overview">
            <header className="tetro-about-landscape">
              <h2 aria-label="Tetro"><TetroLiveBrand variant="about" /></h2>
              <span>{version ? `v${version}` : '…'}</span>
            </header>
            <div className="tetro-about-details">
              <div className="tetro-about-copy">
                <p>Record conversations. Turn them into transcripts, summaries and action items.</p>
                <p>Use local models or connect your own provider.</p>
                <p>Free and open source on{' '}
                  <a href="https://github.com/VanaLabs/tetro" onClick={event => openLink(event, 'GitHub')}>
                    GitHub <ArrowUpRight size={13} aria-hidden="true" />
                  </a>
                </p>
              </div>
              <div className="tetro-about-actions">
                <button type="button" disabled={isChecking} data-available={!!updateInfo?.available}
                  onClick={() => updateInfo?.available ? showUpdateDialog() : void checkForUpdates(true)}>
                  <RefreshCw size={15} aria-hidden="true" />
                  {isChecking ? 'Checking…' : updateInfo?.available ? 'Update available' : 'Check for updates'}
                </button>
                <button type="button" disabled={openingFeedback} aria-busy={openingFeedback}
                  title="Open a public issue on GitHub" onClick={() => void openFeedback()}>
                  <MessageSquare size={15} aria-hidden="true" /> Send feedback
                </button>
              </div>
            </div>
            <Credits />
          </div>
        ) : tab === 'privacy' ? (
          <dl className="tetro-privacy">
            <DiagnosticsSetting />
            {PRIVACY.map(([term, text]) => <div key={term}><dt>{term}</dt><dd>{text}</dd></div>)}
          </dl>
        ) : (
          <div className="tetro-license-text"><pre>{licenses ? reflowLicenseText(licenses) : 'Loading notices…'}</pre></div>
        )}
      </div>
    </div>
  );
}
