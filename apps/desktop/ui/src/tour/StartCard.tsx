// The first-run card (design: FirstRunGuide). It replaces the first-run AI notice: both buttons
// count as having read it. Nothing starts until the person chooses.

import { Button, InlineMessage } from "../components/primitives";
import { START_TEXT } from "./steps";

export function StartCard({ onTour, onSkip }: { onTour: () => void; onSkip: () => void }) {
  return (
    <section className="tour-start" aria-labelledby="tour-start-h" data-testid="tour-start">
      <h2 id="tour-start-h">{START_TEXT.title}</h2>
      <p>{START_TEXT.body}</p>
      <p>{START_TEXT.tour}</p>
      <InlineMessage tone="info">{START_TEXT.help}</InlineMessage>
      <div className="tour-start-actions">
        <Button variant="primary" onClick={onTour} data-testid="tour-start-yes">
          Take the tour
        </Button>
        <Button onClick={onSkip} data-testid="tour-start-no">
          Not now
        </Button>
      </div>
    </section>
  );
}
