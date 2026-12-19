import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { createRef } from "react";
import { afterEach, describe, expect, it } from "vitest";
import { ComposerPlus } from "./ChatView";
import { TooltipProvider } from "./primitives";
import { ToastProvider } from "./toast";

afterEach(cleanup);

describe("ComposerPlus with nothing to put in its menu", () => {
  it("still shows a saved skill as missing, and Remove moves focus to the text", () => {
    const composerRef = createRef<HTMLTextAreaElement>();
    let chosen: string | null = "removed-skill";
    render(
      <ToastProvider>
        <TooltipProvider>
          <textarea ref={composerRef} aria-label="Message" />
          <ComposerPlus
            plusRef={createRef<HTMLButtonElement>()}
            composerRef={composerRef}
            ready
            busy={false}
            attachments={undefined}
            skills={[]}
            skill="removed-skill"
            onSkill={(n) => (chosen = n)}
            onManageSkills={undefined}
          />
        </TooltipProvider>
      </ToastProvider>,
    );
    expect(screen.queryByRole("button", { name: "Add files and skills" })).toBeNull();
    const chip = screen.getByTestId("skill-chip");
    expect(chip.className).toContain("is-missing");
    expect(within(chip).getByRole("button", { name: /Change skill/ }).textContent).toBe("Skill: removed-skill · missing");
    fireEvent.click(within(chip).getByRole("button", { name: "Remove skill removed-skill" }));
    expect(chosen).toBeNull();
    expect(document.activeElement).toBe(composerRef.current);
  });

  it("shows nothing with no skill saved", () => {
    const { container } = render(
      <ComposerPlus
        plusRef={createRef<HTMLButtonElement>()}
        composerRef={createRef<HTMLTextAreaElement>()}
        ready
        busy={false}
        attachments={undefined}
        skills={[]}
        skill={null}
        onSkill={() => {}}
        onManageSkills={undefined}
      />,
    );
    expect(container.innerHTML).toBe("");
  });
});
