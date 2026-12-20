import { Modal } from "./Modal";

const SHORTCUT_GROUPS: { title: string; items: { keys: string[]; label: string }[] }[] = [
  {
    title: "Navigation (Go to)",
    items: [
      { keys: ["g", "o"], label: "Overview" },
      { keys: ["g", "k"], label: "Tasks" },
      { keys: ["g", "p"], label: "Packages" },
      { keys: ["g", "i"], label: "Impact Lookup" },
      { keys: ["g", "b"], label: "Builds" },
      { keys: ["g", "s"], label: "Submit Build" },
      { keys: ["g", "t"], label: "Targets & Tags" },
      { keys: ["g", "d"], label: "Distro Profiles" },
    ],
  },
  {
    title: "Page Actions",
    items: [
      { keys: ["/"], label: "Focus search / filter input" },
      { keys: ["n"], label: "New item in active view (Package / Tag / Target / Profile)" },
      { keys: ["r"], label: "Refresh cluster data" },
      { keys: ["Esc"], label: "Close modal, drawer, or go back from detail" },
      { keys: ["?"], label: "Show this keyboard shortcut guide" },
    ],
  },
  {
    title: "Tabs & Lists",
    items: [
      { keys: ["←", "→"], label: "Switch between focused tabs" },
      { keys: ["Enter"], label: "Open focused row or submit form" },
    ],
  },
];

export function ShortcutHelpModal({ onClose }: { onClose: () => void }) {
  return (
    <Modal title="Keyboard Shortcuts" subtitle="Quick navigation on desktop keyboards" onClose={onClose}>
      <div className="space-y-5">
        {SHORTCUT_GROUPS.map((group) => (
          <div key={group.title} className="space-y-2">
            <h3 className="text-[11px] font-semibold uppercase tracking-wide text-gray-500">
              {group.title}
            </h3>
            <div className="divide-y divide-gray-100 border border-gray-200 rounded-md">
              {group.items.map((item) => (
                <div
                  key={item.label}
                  className="px-3 py-2 flex items-center justify-between gap-3 text-xs"
                >
                  <span className="text-gray-700">{item.label}</span>
                  <span className="inline-flex items-center gap-1 shrink-0">
                    {item.keys.map((k, idx) => (
                      <span key={`${k}-${idx}`} className="inline-flex items-center gap-1">
                        {idx > 0 && <span className="text-[10px] text-gray-400">then</span>}
                        <kbd className="kbd-hint">{k}</kbd>
                      </span>
                    ))}
                  </span>
                </div>
              ))}
            </div>
          </div>
        ))}
      </div>
    </Modal>
  );
}
