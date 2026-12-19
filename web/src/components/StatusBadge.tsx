import type { BuildState } from "../types";

const STYLES: Record<BuildState, string> = {
  queued: "bg-gray-100 text-gray-700 border-gray-200",
  preparing: "bg-blue-50 text-blue-700 border-blue-200",
  env_building: "bg-blue-50 text-blue-700 border-blue-200",
  building: "bg-indigo-50 text-indigo-700 border-indigo-200",
  signing: "bg-amber-50 text-amber-700 border-amber-200",
  indexing: "bg-amber-50 text-amber-700 border-amber-200",
  succeeded: "bg-emerald-50 text-emerald-700 border-emerald-200",
  failed: "bg-rose-50 text-rose-700 border-rose-200",
  canceled: "bg-gray-100 text-gray-500 border-gray-200",
};

const LABELS: Record<BuildState, string> = {
  queued: "Queued",
  preparing: "Prep",
  env_building: "Env Image",
  building: "Building",
  signing: "Signing",
  indexing: "Indexing",
  succeeded: "Succeeded",
  failed: "Failed",
  canceled: "Canceled",
};

export function StatusBadge({ state }: { state: BuildState }) {
  return (
    <span
      className={`inline-flex items-center rounded-full border px-2 py-0.5 text-xs font-medium ${STYLES[state]}`}
    >
      {LABELS[state]}
    </span>
  );
}
