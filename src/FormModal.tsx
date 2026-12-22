import type { RefObject } from "react";
import type { Activity } from "./Activity";
import Dialog from "./Dialog";

function FormModal({
  onSubmit,
  isSubmitting,
  defaultValues,
  onClose,
  error,
  returnFocusRef,
}: {
  onSubmit: (data: Omit<Activity, "id">) => Promise<void>;
  isSubmitting: boolean;
  defaultValues?: Activity;
  onClose: () => void;
  error?: string | null;
  returnFocusRef?: RefObject<HTMLElement | null>;
}) {
  const isEditing = Boolean(defaultValues);

  const handleSubmit = async (event: React.FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const formData = new FormData(event.currentTarget);

    const data: Omit<Activity, "id"> = {
      name: String(formData.get("name") ?? ""),
      typical_time: String(formData.get("typical_time") ?? ""),
      duration_minutes: Number(formData.get("duration_minutes") ?? 0),
      allowed_apps: String(formData.get("allowed_apps") ?? "")
        .split(",")
        .map((value) => value.trim())
        .filter(Boolean),
      allowed_websites: String(formData.get("allowed_websites") ?? "")
        .split(",")
        .map((value) => value.trim())
        .filter(Boolean),
    };

    await onSubmit(data);
  };

  return (
    <Dialog
      ariaLabel={isEditing ? "Edit activity" : "New activity"}
      className="editor"
      onClose={onClose}
      canClose={!isSubmitting}
      returnFocusRef={returnFocusRef}
    >
      <div className="paneltop">
        <span className="lbl">{isEditing ? "Edit activity" : "New activity"}</span>
        <button
          type="button"
          className="x"
          onClick={onClose}
          disabled={isSubmitting}
          aria-label="Close"
        >
          ×
        </button>
      </div>
      <h2>{isEditing ? "Edit activity" : "New activity"}</h2>
      {error && (
        <p role="alert" className="callout alert panel-alert">
          {error}
        </p>
      )}
      <form onSubmit={handleSubmit}>
        <label className="field" htmlFor="name">
          <span>Name</span>
          <input
            autoFocus
            data-autofocus
            required
            type="text"
            name="name"
            id="name"
            defaultValue={defaultValues?.name}
            placeholder="Activity name"
          />
        </label>
        <div className="pair">
          <label className="field" htmlFor="typical_time">
            <span>Usual time</span>
            <input
              required
              type="time"
              name="typical_time"
              id="typical_time"
              defaultValue={defaultValues?.typical_time ?? "09:00"}
            />
          </label>
          <label className="field" htmlFor="duration_minutes">
            <span>Duration · minutes</span>
            <input
              required
              min={1}
              type="number"
              name="duration_minutes"
              id="duration_minutes"
              defaultValue={defaultValues?.duration_minutes ?? 60}
              placeholder="60"
            />
          </label>
        </div>
        <label className="field" htmlFor="allowed_apps">
          <span>Allowed applications</span>
          <input
            type="text"
            name="allowed_apps"
            id="allowed_apps"
            defaultValue={defaultValues?.allowed_apps?.join(", ")}
            placeholder="Zed, Firefox, Anki"
          />
        </label>
        <label className="field" htmlFor="allowed_websites">
          <span>Allowed websites</span>
          <input
            type="text"
            name="allowed_websites"
            id="allowed_websites"
            defaultValue={defaultValues?.allowed_websites?.join(", ")}
            placeholder="github.com, docs.rs"
          />
        </label>
        <p className="field-hint">
          Enter domains separated by commas. Subdomains are included automatically.
        </p>
        <div className="actions">
          <button
            type="button"
            className="textlink"
            disabled={isSubmitting}
            onClick={() => onClose()}
          >
            Cancel
          </button>
          <button type="submit" className="btn" disabled={isSubmitting}>
            {isSubmitting ? "Saving..." : "Save activity"}
          </button>
        </div>
      </form>
    </Dialog>
  );
}
export default FormModal;
