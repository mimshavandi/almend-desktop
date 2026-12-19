// The first-run card (design: FirstRunGuide). It replaces the first-run AI notice: both buttons
// count as having read it. Nothing starts until the person chooses.

import { Button, InlineMessage } from "../components/primitives";
import { useTourText } from "./text";

export function StartCard({ onTour, onSkip }: { onTour: () => void; onSkip: () => void }) {
  const { t, lang, dir } = useTourText();
  return (
    <section className="tour-start" aria-labelledby="tour-start-h" data-testid="tour-start" lang={lang} dir={dir}>
      <h2 id="tour-start-h">{t.start.title}</h2>
      <p>{t.start.body}</p>
      <p>{t.start.tour}</p>
      <InlineMessage tone="info">{t.start.help}</InlineMessage>
      <div className="tour-start-actions">
        <Button variant="primary" onClick={onTour} data-testid="tour-start-yes">
          {t.start.take}
        </Button>
        <Button onClick={onSkip} data-testid="tour-start-no">
          {t.start.notNow}
        </Button>
      </div>
    </section>
  );
}
