import React from 'react';
import { TetroBrand } from '@/components/tetro/TetroBrand';
import { ArrowRight, FileDown, Languages, ListChecks, ShieldCheck } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { OnboardingContainer } from '../OnboardingContainer';
import { useOnboarding } from '@/contexts/OnboardingContext';
import styles from './WelcomeStep.module.css';

export function WelcomeStep({ totalSteps }: { totalSteps: number }) {
  const { goNext } = useOnboarding();

  const features = [
    { icon: ShieldCheck, title: 'Local by default', text: 'Built-in models process recordings on your device.' },
    { icon: Languages, title: 'Transcribe in your language', text: 'Choose a speech model for Armenian, English and more.' },
    { icon: ListChecks, title: 'Keep track of tasks', text: 'Action items from your summaries appear in one list.' },
    { icon: FileDown, title: 'Share your notes', text: 'Export a summary or transcript as PDF or Markdown.' },
  ];

  return (
    <OnboardingContainer
      title={
        <>
          <span className={styles.greeting}>Welcome to</span>
          <span className={styles.brandLine}>
            <TetroBrand variant="welcome" />
            <span className="sr-only">Tetro</span>
          </span>
        </>
      }
      description="Follow the transcript as you record. Get a summary when you want one."
      step={1}
      totalSteps={totalSteps}
      footer={<Button onClick={goNext} className="tetro-key tetro-key-amber">Get started <ArrowRight aria-hidden="true" /></Button>}
    >
      <div className={styles.features}>
        {features.map(({ icon: Icon, title, text }) => (
          <div key={title} className={styles.feature}>
            <span aria-hidden="true"><Icon /></span>
            <div><strong>{title}</strong><p>{text}</p></div>
          </div>
        ))}
      </div>
    </OnboardingContainer>
  );
}
