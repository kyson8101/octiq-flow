import { useEffect, useState } from "react";
import {
  lastRunText, loadWeeklyReview, minuteToTime, nextRunText, runWeeklyReview, saveWeeklyReview,
  timeToMinute, WEEKDAYS, type ReviewLead, type ReviewSettings, type ReviewState, type RunNow,
} from "../lib/weeklyReview";
import "./WeeklyReviewSettings.css";

/** Settings → Weekly review: once a week the host opens one review chat for
 *  each lead, seeded with a digest it builds itself. Choosing applies at once. */
export function WeeklyReviewSettings({ onOpenChat }: { onOpenChat?: (chatId: string) => void }) {
  const [state, setState] = useState<ReviewState | null>(null);
  const [unread, setUnread] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [running, setRunning] = useState<string | null>(null);
  const [results, setResults] = useState<Record<string, RunNow>>({});

  const reload = () => loadWeeklyReview().then(setState);
  useEffect(() => {
    let alive = true;
    loadWeeklyReview()
      .then((value) => { if (alive) setState(value); })
      .catch((reason) => { if (alive) setUnread(String((reason as Error).message ?? reason)); });
    return () => { alive = false; };
  }, []);

  async function change(next: ReviewSettings) {
    if (busy) return;
    setBusy(true); setError("");
    try { await saveWeeklyReview(next); await reload(); }
    catch (reason) { setError(String((reason as Error).message ?? reason)); }
    finally { setBusy(false); }
  }

  async function run(lead: ReviewLead) {
    if (running) return;
    setRunning(lead.id); setError("");
    try {
      const result = await runWeeklyReview(lead.id);
      setResults((old) => ({ ...old, [lead.id]: result }));
      await reload();
    } catch (reason) { setError(String((reason as Error).message ?? reason)); }
    finally { setRunning(null); }
  }

  return <section className="settings-section" aria-labelledby="weekly-review-title">
    <header className="settings-section-head"><div>
      <h2 id="weekly-review-title">Weekly review</h2>
      <p>Each week every lead opens a review chat with a digest of its team's work. Anything it wants to write waits for your Allow.</p>
    </div></header>
    <WeeklyReviewBlock state={state} unread={unread} busy={busy} running={running} error={error} results={results}
      onChange={(next) => void change(next)} onRun={(lead) => void run(lead)} onOpenChat={onOpenChat} />
  </section>;
}

export function WeeklyReviewBlock({ state, unread, busy, running, error, results, onChange, onRun, onOpenChat }: {
  state: ReviewState | null; unread: string; busy: boolean; running: string | null; error: string;
  results: Record<string, RunNow>; onChange: (next: ReviewSettings) => void; onRun: (lead: ReviewLead) => void;
  onOpenChat?: (chatId: string) => void;
}) {
  if (unread) return <details className="weekly-review-refusal"><summary>Could not read the weekly review</summary><p>{unread}</p></details>;
  if (!state) return <p className="set-hint">Loading the weekly review…</p>;
  const { settings } = state;
  return <div className="weekly-review">
    <fieldset disabled={busy} className="weekly-review-when">
      <label className="weekly-review-toggle">
        <input type="checkbox" role="switch" checked={settings.enabled} aria-label="Weekly review"
          onChange={(event) => onChange({ ...settings, enabled: event.target.checked })} />
        <span>{settings.enabled ? "On" : "Off"}</span>
      </label>
      <label>Day
        <select aria-label="Day of the week" value={settings.weekday}
          onChange={(event) => onChange({ ...settings, weekday: Number(event.target.value) })}>
          {WEEKDAYS.map((name, index) => <option key={name} value={index}>{name}</option>)}
        </select>
      </label>
      <label>Time
        <input type="time" aria-label="Time of day" value={minuteToTime(settings.minute)}
          onChange={(event) => {
            const minute = timeToMinute(event.target.value);
            if (minute !== null) onChange({ ...settings, minute });
          }} />
      </label>
    </fieldset>
    <p className="set-hint" aria-live="polite">Next: {nextRunText(state)}. Server time. A week missed while the server was down runs once when it is back.</p>
    {state.rosterError && <p className="set-warn" role="alert">The team could not be read, so no review was opened: {state.rosterError}</p>}
    {!state.rosterError && state.leads.length === 0 && <p className="set-hint">No lead yet. A lead is an agent that reports to nobody.</p>}
    <ul className="weekly-review-leads">
      {state.leads.map((lead) => {
        const result = results[lead.id];
        const chatId = result?.status === "chat" ? result.chatId : lead.chatId;
        return <li key={lead.id}>
          <div className="weekly-review-lead">
            <strong>{lead.name}</strong>
            <span className="set-hint">{lastRunText(lead)}</span>
            {lead.lastWeek && <span className="set-hint">Week of {lead.lastWeek}</span>}
          </div>
          <div className="weekly-review-actions">
            {chatId && onOpenChat && <button type="button" className="settings-secondary" onClick={() => onOpenChat(chatId)}>Open chat</button>}
            <button type="button" className="settings-secondary" disabled={busy || running !== null} onClick={() => onRun(lead)}
              aria-label={`Run the review for ${lead.name} now`}>{running === lead.id ? "Starting…" : "Run now"}</button>
          </div>
          {result?.status === "skipped" && <p className="set-warn" role="status">Not opened: {result.reason}</p>}
          {result?.status === "waiting" && <p className="set-hint" role="status">Another start is in progress. Try again in a moment.</p>}
        </li>;
      })}
    </ul>
    {error && <details className="weekly-review-refusal" open><summary>Not saved</summary><p>{error}</p></details>}
  </div>;
}
