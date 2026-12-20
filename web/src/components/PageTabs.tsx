import { type ReactNode, useRef } from "react";

export interface PageTabItem<K extends string> {
  key: K;
  label: string;
  count?: number;
}

/**
 * Accessible underline tab strip with mobile horizontal scrolling, keyboard
 * ArrowLeft / ArrowRight / Home / End navigation, and a right-aligned action
 * slot that stacks cleanly on narrow viewports.
 */
export function PageTabs<K extends string>({
  tabs,
  active,
  onChange,
  actions,
  ariaLabel,
}: {
  tabs: PageTabItem<K>[];
  active: K;
  onChange: (key: K) => void;
  actions?: ReactNode;
  ariaLabel: string;
}) {
  const btnRefs = useRef<(HTMLButtonElement | null)[]>([]);

  const handleKeyDown = (e: React.KeyboardEvent, idx: number) => {
    let nextIdx = -1;
    if (e.key === "ArrowRight") nextIdx = (idx + 1) % tabs.length;
    else if (e.key === "ArrowLeft") nextIdx = (idx - 1 + tabs.length) % tabs.length;
    else if (e.key === "Home") nextIdx = 0;
    else if (e.key === "End") nextIdx = tabs.length - 1;
    if (nextIdx === -1) return;
    e.preventDefault();
    const targetTab = tabs[nextIdx];
    onChange(targetTab.key);
    btnRefs.current[nextIdx]?.focus();
  };

  return (
    <div className="flex flex-col sm:flex-row sm:items-center sm:justify-between gap-3 border-b border-gray-200">
      <div
        role="tablist"
        aria-label={ariaLabel}
        className="flex items-center gap-1 overflow-x-auto no-scrollbar -mb-px"
      >
        {tabs.map((tab, idx) => {
          const isActive = tab.key === active;
          return (
            <button
              key={tab.key}
              ref={(el) => {
                btnRefs.current[idx] = el;
              }}
              type="button"
              role="tab"
              aria-selected={isActive}
              tabIndex={isActive ? 0 : -1}
              onClick={() => onChange(tab.key)}
              onKeyDown={(e) => handleKeyDown(e, idx)}
              className={`min-h-[42px] px-3.5 py-2 text-sm font-medium whitespace-nowrap border-b-2 transition-colors inline-flex items-center gap-2 shrink-0 ${
                isActive
                  ? "border-blue-600 text-blue-600"
                  : "border-transparent text-gray-500 hover:text-gray-900 hover:border-gray-300"
              }`}
            >
              <span>{tab.label}</span>
              {typeof tab.count === "number" && (
                <span
                  className={`font-mono text-[11px] px-1.5 py-0.5 rounded-full ${
                    isActive ? "bg-blue-50 text-blue-700" : "bg-gray-100 text-gray-600"
                  }`}
                >
                  {tab.count}
                </span>
              )}
            </button>
          );
        })}
      </div>

      {actions && (
        <div className="flex flex-wrap items-center gap-2 pb-3 sm:pb-2 shrink-0">{actions}</div>
      )}
    </div>
  );
}
