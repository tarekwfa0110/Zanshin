import { Link } from "react-router-dom";

type TopBarProps = {
  page: "today" | "activities";
  sessionActive: boolean;
};

export default function TopBar({ page, sessionActive }: TopBarProps) {
  const todayCurrent = page === "today" && !sessionActive;
  const activitiesCurrent = page === "activities";

  return (
    <header className="top">
      <Link className="brand" to="/" aria-label="Zanshin home">
        <span className="seal" aria-hidden="true">
          残心
        </span>
        <b>Zanshin</b>
      </Link>
      <nav aria-label="Primary">
        <Link
          to="/"
          className={todayCurrent ? "on" : undefined}
          aria-current={todayCurrent ? "page" : undefined}
        >
          Today
        </Link>
        <Link
          to="/all-activities"
          className={activitiesCurrent ? "on" : undefined}
          aria-current={activitiesCurrent ? "page" : undefined}
        >
          Activities
        </Link>
      </nav>
      <div className="who" aria-hidden="true">
        <b>T</b>
      </div>
    </header>
  );
}
