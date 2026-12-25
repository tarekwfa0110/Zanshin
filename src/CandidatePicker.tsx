import { useMemo, useRef, useState } from "react";
import type { KeyboardEvent, ReactNode } from "react";

export type PickerCandidate = {
  value: string;
  label: string;
  detail?: string | null;
  source: string;
};

type CandidatePickerProps = {
  id: string;
  label: string;
  selected: string[];
  onChange: (next: string[]) => void;
  candidates: PickerCandidate[];
  loading: boolean;
  error: string | null;
  onRetry?: () => void;
  sourceOrder: string[];
  sourceLabels: Record<string, string>;
  placeholder: string;
  freeTextLabel: string;
  disabled?: boolean;
  footer?: ReactNode;
};

function matchesQuery(candidate: PickerCandidate, query: string): boolean {
  if (!query) return true;
  const haystack = `${candidate.value} ${candidate.label} ${candidate.detail ?? ""}`.toLowerCase();
  return haystack.includes(query);
}

function sameValue(first: string, second: string): boolean {
  return first.trim().toLowerCase() === second.trim().toLowerCase();
}

export default function CandidatePicker({
  id,
  label,
  selected,
  onChange,
  candidates,
  loading,
  error,
  onRetry,
  sourceOrder,
  sourceLabels,
  placeholder,
  freeTextLabel,
  disabled = false,
  footer,
}: CandidatePickerProps) {
  const [query, setQuery] = useState("");
  const inputRef = useRef<HTMLInputElement>(null);

  const candidateByValue = useMemo(() => {
    const map = new Map<string, PickerCandidate>();
    for (const candidate of candidates) {
      map.set(candidate.value.toLowerCase(), candidate);
    }
    return map;
  }, [candidates]);

  const labelForValue = (value: string) =>
    candidateByValue.get(value.toLowerCase())?.label ?? value;

  const trimmedQuery = query.trim();
  const normalizedQuery = trimmedQuery.toLowerCase();
  const filtered = useMemo(
    () =>
      candidates.filter(
        (candidate) =>
          matchesQuery(candidate, normalizedQuery) &&
          !selected.some((value) => sameValue(value, candidate.value)),
      ),
    [candidates, normalizedQuery, selected],
  );

  const grouped = useMemo(() => {
    const groups = new Map<string, PickerCandidate[]>();
    for (const source of sourceOrder) {
      groups.set(source, []);
    }
    for (const candidate of filtered) {
      const group = groups.get(candidate.source);
      if (group) {
        group.push(candidate);
      } else {
        const created = groups.get("other") ?? [];
        created.push(candidate);
        groups.set("other", created);
      }
    }
    return [...groups.entries()].filter(([, items]) => items.length > 0);
  }, [filtered, sourceOrder]);

  const exactMatch = trimmedQuery
    ? candidates.some(
        (candidate) =>
          sameValue(candidate.value, trimmedQuery) ||
          sameValue(candidate.label, trimmedQuery),
      )
    : false;
  const canAddFreeText =
    trimmedQuery.length > 0 &&
    !selected.some((value) => sameValue(value, trimmedQuery)) &&
    !exactMatch;

  const findExactCandidate = (text: string) =>
    candidates.find(
      (candidate) =>
        sameValue(candidate.value, text) || sameValue(candidate.label, text),
    );

  const addValues = (raw: string) => {
    const parts = raw
      .split(/[,\n]/)
      .map((part) => part.trim())
      .filter(Boolean);
    if (parts.length === 0) return;
    const next = [...selected];
    for (const part of parts) {
      const resolved = findExactCandidate(part)?.value ?? part;
      if (!next.some((value) => sameValue(value, resolved))) {
        next.push(resolved);
      }
    }
    onChange(next);
    setQuery("");
  };

  const toggleCandidate = (candidate: PickerCandidate) => {
    if (selected.some((value) => sameValue(value, candidate.value))) {
      onChange(selected.filter((value) => !sameValue(value, candidate.value)));
    } else {
      onChange([...selected, candidate.value]);
    }
  };

  const removeValue = (value: string) => {
    onChange(selected.filter((existing) => !sameValue(existing, value)));
  };

  const handleKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === "Enter" || event.key === ",") {
      event.preventDefault();
      addValues(query);
    } else if (event.key === "Backspace" && query === "" && selected.length > 0) {
      event.preventDefault();
      onChange(selected.slice(0, -1));
    }
  };

  return (
    <div className="field picker">
      <label className="picker-label" htmlFor={id}>
        {label}
      </label>
      {selected.length > 0 && (
        <div className="picker-selected" aria-label={`${label} selected`}>
          {selected.map((value) => (
            <button
              key={value}
              type="button"
              className="chip chip-remove"
              onClick={() => removeValue(value)}
              disabled={disabled}
              aria-label={`Remove ${labelForValue(value)}`}
              title={`Remove ${labelForValue(value)}`}
            >
              {labelForValue(value)} <b aria-hidden="true">×</b>
            </button>
          ))}
        </div>
      )}
      <div className="picker-search">
        <input
          ref={inputRef}
          type="text"
          id={id}
          value={query}
          onChange={(event) => {
            const next = event.target.value;
            if (/[,\n]/.test(next)) {
              addValues(next);
            } else {
              setQuery(next);
            }
          }}
          onKeyDown={handleKeyDown}
          onBlur={() => {
            // Commit any un-chipped free text when the field loses focus
            // (e.g. clicking Save) so typed values are never silently dropped.
            if (trimmedQuery && !disabled) addValues(query);
          }}
          placeholder={placeholder}
          disabled={disabled}
          autoComplete="off"
        />
        {canAddFreeText && (
          <button
            type="button"
            className="picker-add"
            onClick={() => addValues(query)}
            disabled={disabled}
          >
            {freeTextLabel} “{trimmedQuery}”
          </button>
        )}
      </div>
      {loading && <p className="picker-note">Loading suggestions…</p>}
      {error && (
        <div role="alert" className="callout warning picker-note">
          Couldn't load suggestions: {error}
          {onRetry && (
            <button
              type="button"
              className="textlink picker-retry"
              onClick={onRetry}
              disabled={disabled}
            >
              Retry
            </button>
          )}
        </div>
      )}
      {!loading && !error && candidates.length === 0 && (
        <p className="picker-note">No suggestions found — type a value above.</p>
      )}
      {!loading && !error && candidates.length > 0 && (
        <div className="picker-list" role="group" aria-label={`${label} suggestions`}>
          {grouped.length === 0 ? (
            <p className="picker-note">
              {trimmedQuery
                ? "No matching suggestions — use the add button to enter it manually."
                : "Every suggestion is already selected."}
            </p>
          ) : (
            grouped.map(([source, items]) => (
              <div key={source} className="picker-group">
                <div className="picker-group-title">
                  {sourceLabels[source] ?? source}
                </div>
                <div className="picker-options">
                  {items.slice(0, 80).map((candidate) => (
                    <button
                      key={candidate.value}
                      type="button"
                      className="picker-option"
                      onClick={() => toggleCandidate(candidate)}
                      onMouseDown={(event) => event.preventDefault()}
                      disabled={disabled}
                    >
                      <span className="picker-option-label">{candidate.label}</span>
                      {candidate.detail && (
                        <span className="picker-option-detail">{candidate.detail}</span>
                      )}
                    </button>
                  ))}
                  {items.length > 80 && (
                    <p className="picker-note">
                      Showing 80 of {items.length} — refine the search to see more.
                    </p>
                  )}
                </div>
              </div>
            ))
          )}
        </div>
      )}
      {footer}
    </div>
  );
}
