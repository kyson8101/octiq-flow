// A step list: at the call that wrote it, or following the bottom of the chat
// (`lib/stepList` says which).
//
// Labels and marks only. The active step spins while the chat can still move it
// and stands still once it cannot: a list left mid-step is a fact about where
// it stopped, not work in progress.
import type { Step } from "../lib/stepList";

const SAID: Record<Step["state"], string> = {
  done: "Done",
  active: "In progress",
  pending: "Not started",
};

export function StepCard({ steps, live, className }: { steps: Step[]; live?: boolean; className?: string }) {
  return (
    <ol className={className ? `step-card ${className}` : "step-card"} aria-label="Steps">
      {steps.map((step, i) => (
        <li key={i} className="step" data-state={step.state}>
          <span
            className={`step-mark${live && step.state === "active" ? " is-live" : ""}`}
            role="img"
            aria-label={SAID[step.state]}
          >
            <Mark state={step.state} />
          </span>
          <span className="step-title">{step.title}</span>
        </li>
      ))}
    </ol>
  );
}

function Mark({ state }: { state: Step["state"] }) {
  return (
    <svg width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
      {state === "done" ? (
        <>
          <circle cx="8" cy="8" r="7" fill="currentColor" />
          <path d="m4.8 8.2 2.2 2.2 4.2-4.4" stroke="var(--bg-1)" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
        </>
      ) : state === "active" ? (
        <>
          <circle cx="8" cy="8" r="6.2" stroke="currentColor" strokeWidth="1.6" opacity="0.25" />
          <path d="M8 1.8a6.2 6.2 0 0 1 6.2 6.2" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" />
        </>
      ) : (
        <circle cx="8" cy="8" r="6.2" stroke="currentColor" strokeWidth="1.4" strokeDasharray="2.6 2.4" />
      )}
    </svg>
  );
}
