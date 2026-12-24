import { Link } from "react-router-dom";

export type TopBarPage = "today" | "activities" | "stats" | "settings" | "diagnostics";

type TopBarProps = {
  page: TopBarPage;
  sessionActive: boolean;
};

const LINKS: { page: TopBarPage; to: string; label: string; shortcut: string }[] = [
  { page: "today", to: "/", label: "Today", shortcut: "Alt+1" },
  { page: "activities", to: "/all-activities", label: "Activities", shortcut: "Alt+2" },
  { page: "stats", to: "/stats", label: "History", shortcut: "Alt+3" },
  { page: "settings", to: "/settings", label: "Settings", shortcut: "Alt+4" },
  { page: "diagnostics", to: "/diagnostics", label: "Diagnostics", shortcut: "Alt+5" },
];

export default function TopBar({ page, sessionActive }: TopBarProps) {
  return (
    <header className="top">
      <Link className="brand" to="/" aria-label="Zanshin home">
        <span className="seal" aria-hidden="true">
          残心
        </span>
        <b>Zanshin</b>
      </Link>
      <nav aria-label="Primary">
        {LINKS.map((link) => {
          const current =
            link.page === page && !(link.page === "today" && sessionActive);
          return (
            <Link
              key={link.page}
              to={link.to}
              title={link.shortcut}
              className={current ? "on" : undefined}
              aria-current={current ? "page" : undefined}
            >
              {link.label}
            </Link>
          );
        })}
      </nav>
      <div className="who" aria-hidden="true">
        <b>T</b>
      </div>
    </header>
  );
}
