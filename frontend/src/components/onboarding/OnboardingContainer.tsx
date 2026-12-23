import React, { useEffect, useRef } from 'react';
import { Monitor, Sun, Moon } from 'lucide-react';
import { Segmented } from '@/components/tetro/SettingRow';
import { ProgressIndicator } from './shared/ProgressIndicator';
import { useOnboarding } from '@/contexts/OnboardingContext';
import type { OnboardingContainerProps } from '@/types/onboarding';
import { useTheme } from '@/contexts/ThemeContext';
import styles from './OnboardingContainer.module.css';

export function OnboardingContainer({
  title, description, children, footer, step, totalSteps, navigationDisabled,
}: OnboardingContainerProps) {
  const { goToStep } = useOnboarding();
  const { preference, setPreference } = useTheme();
  const heading = useRef<HTMLHeadingElement>(null);

  useEffect(() => {
    heading.current?.focus({ preventScroll: true });
  }, [step]);

  return (
    <main className={styles.shell} data-step={step} aria-labelledby="setup-title">
      <div className={styles.bar}>
        <ProgressIndicator current={step} total={totalSteps} onStepClick={navigationDisabled ? undefined : goToStep} />
        <Segmented label="Appearance" value={preference} onChange={setPreference} options={[
          { value: 'light', label: <><Sun size={14} aria-hidden="true" />Light</> },
          { value: 'dark', label: <><Moon size={14} aria-hidden="true" />Dark</> },
          { value: 'system', label: <><Monitor size={14} aria-hidden="true" />System</> },
        ]} />
      </div>
      <div className={styles.page}>
        <header className={styles.header}>
          <h1 className={styles.heading} ref={heading} tabIndex={-1} id="setup-title">{title}</h1>
          {description && <p className={styles.description}>{description}</p>}
        </header>
        <div className={styles.content}>{children}</div>
        {footer && <footer className={styles.footer}>{footer}</footer>}
      </div>
    </main>
  );
}
