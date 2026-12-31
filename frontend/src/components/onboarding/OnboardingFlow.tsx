import React, { useEffect } from 'react';
import { LanguageStep } from './steps/LanguageStep';
import { useOnboarding } from '@/contexts/OnboardingContext';
import {
  WelcomeStep,
  PermissionsStep,
  DownloadProgressStep,
} from './steps';

interface OnboardingFlowProps {
  onComplete: () => void;
}

export function OnboardingFlow({ onComplete }: OnboardingFlowProps) {
  const { currentStep } = useOnboarding();
  const [isMac, setIsMac] = React.useState<boolean | null>(null);

  useEffect(() => {
    // Check if running on macOS
    // The OS plugin isn't registered in the native app, so read its data only when present
    // and otherwise fall back to the WebView's user agent (always "Macintosh" on macOS).
    const checkPlatform = () => {
      const os = (window as unknown as { __TAURI_OS_PLUGIN_INTERNALS__?: { platform?: string } }).__TAURI_OS_PLUGIN_INTERNALS__;
      setIsMac(os?.platform ? os.platform === 'macos' : /Mac/.test(navigator.userAgent));
    };
    checkPlatform();
  }, []);


  if (isMac === null) return null;
  // A saved permissions step only exists on macOS.
  const step = isMac ? currentStep : Math.min(currentStep, 3);

  return (
    <div className="tetro-shell onboarding-flow">
      {step === 1 && <WelcomeStep totalSteps={isMac ? 4 : 3} />}
      {step === 2 && <LanguageStep isMac={isMac} />}
      {step === 3 && <DownloadProgressStep isMac={isMac} />}
      {step === 4 && isMac && <PermissionsStep />}
    </div>
  );
}
