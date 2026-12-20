import { useCallback, useEffect, useState } from "react";
import { ArrowUpRight, Copy, GitCommitHorizontal, X } from "lucide-react";
import { api, formatDuration, formatTimestamp } from "../api";
import { useEscape } from "../hooks/useKeyboardShortcuts";
import type { TaskDetailResponse, TaskRecord, TaskState } from "../types";

type DrawerTab = "logs" | "details";

const TERMINAL_STATES = new Set<TaskState>(["succeeded", "failed", "canceled"]);

export function TaskStateBadge({ state, stage }: { state: TaskState; stage?: string | null }) {
  const styles: Record<TaskState, string> = {
    queued: "bg-gray-100 text-gray-700 border-gray-200",
    leased: "bg-blue-50 text-blue-700 border-blue-200",
    running: "bg-indigo-50 text-indigo-700 border-indigo-200",
    succeeded: "bg-emerald-50 text-emerald-700 border-emerald-200",
    failed: "bg-rose-50 text-rose-700 border-rose-200",
    canceled: "bg-gray-100 text-gray-500 border-gray-200",
  };
  const labels: Record<TaskState, string> = {
    queued: "Queued",
    leased: "Leased",
    running: "Running",
    succeeded: "Succeeded",
    failed: "Failed",
    canceled: "Canceled",
  };
  const showStage =
    stage &&
    !TERMINAL_STATES.has(state) &&
    stage !== state &&
    stage !== "done" &&
    stage !== "error";

  return (
    <span
      className={`inline-flex max-w-full items-center gap-1 rounded-full border px-2 py-0.5 text-xs font-medium whitespace-nowrap overflow-hidden ${styles[state]}`}
    >
      {(state === "running" || state === "leased") && (
        <span className="w-1.5 h-1.5 rounded-full bg-current animate-pulse shrink-0" />
      )}
      <span className="shrink-0">{labels[state]}</span>
      {showStage && <span className="font-mono text-[10px] opacity-80 truncate">· {stage}</span>}
    </span>
  );
}

export function TaskDetailDrawer({
  taskId,
  initialTask,
  onClose,
  onSelectTask,
  onOpenBuild,
  onRefresh,
  onNotify,
}: {
  taskId: string;
  initialTask?: TaskRecord | null;
  onClose: () => void;
  onSelectTask: (id: string) => void;
  onOpenBuild: (buildId: string) => void;
  onRefresh: () => void;
  onNotify: (msg: string) => void;
}) {
  useEscape(onClose);
  const [tab, setTab] = useState<DrawerTab>("logs");
  const [detail, setDetail] = useState<TaskDetailResponse | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const loadDetail = useCallback(async () => {
    try {
      const res = await api.task(taskId);
      setDetail(res);
      setError(null);
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setLoading(false);
    }
  }, [taskId]);

  useEffect(() => {
    setLoading(true);
    setDetail(null);
    setError(null);
    loadDetail();
  }, [loadDetail]);

  const activeTask = detail?.task ?? initialTask ?? null;
  const isTerminal = activeTask ? TERMINAL_STATES.has(activeTask.state) : false;

  useEffect(() => {
    if (isTerminal) return;
    const timer = setInterval(loadDetail, 2000);
    return () => clearInterval(timer);
  }, [isTerminal, loadDetail]);

  const handleCopyId = async () => {
    try {
      await navigator.clipboard.writeText(taskId);
      onNotify("Copied task ID");
    } catch {
      onNotify("Could not copy task ID");
    }
  };

  const handleCancel = async () => {
    if (!activeTask) return;
    try {
      await api.cancelTask(activeTask.id);
      onNotify(`Canceled task ${activeTask.id.slice(0, 8)}`);
      await loadDetail();
      onRefresh();
    } catch (e) {
      onNotify((e as Error).message);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 bg-black/25 flex justify-end"
      onClick={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div
        role="dialog"
        aria-label="Task Detail"
        className="w-full max-w-2xl h-full bg-white border-l border-gray-200 shadow-xl flex flex-col"
      >
        {/* Header */}
        <div className="px-5 py-4 border-b border-gray-200 flex items-start justify-between gap-3 shrink-0 bg-white">
          <div className="min-w-0 space-y-1.5">
            <div className="flex flex-wrap items-center gap-2">
              <span className="font-mono text-xs font-semibold px-2 py-0.5 rounded bg-gray-100 text-gray-800 border border-gray-200">
                {activeTask?.method ?? "task"}
              </span>
              {activeTask && <TaskStateBadge state={activeTask.state} stage={activeTask.stage} />}
              <button
                type="button"
                onClick={handleCopyId}
                title="Copy full task ID"
                className="inline-flex items-center gap-1 font-mono text-[11px] text-gray-500 hover:text-blue-600"
              >
                {taskId.slice(0, 8)}
                <Copy className="w-3 h-3" />
              </button>
            </div>
            <h2 className="text-sm font-semibold text-gray-900 break-all">
              {activeTask?.label || taskId}
            </h2>
          </div>
          <div className="flex items-center gap-2 shrink-0">
            {activeTask && !isTerminal && (
              <button
                type="button"
                onClick={handleCancel}
                className="px-2.5 py-1.5 text-xs font-medium rounded-md border border-rose-200 text-rose-700 hover:bg-rose-50"
              >
                Cancel
              </button>
            )}
            <button
              type="button"
              onClick={onClose}
              aria-label="Close task detail"
              className="p-1.5 rounded-md text-gray-400 hover:text-gray-700 hover:bg-gray-100"
            >
              <X className="w-4 h-4" />
            </button>
          </div>
        </div>

        {/* Content */}
        <div className="flex-1 overflow-y-auto p-5 space-y-5">
          {error && (
            <div className="p-3 rounded-md border border-rose-200 bg-rose-50 text-xs text-rose-700">
              {error}
            </div>
          )}

          {activeTask && (
            <>
              {activeTask.error_message && (
                <div className="p-3 rounded-md border border-rose-200 bg-rose-50 text-xs text-rose-800 font-mono whitespace-pre-wrap break-words">
                  {activeTask.error_message}
                </div>
              )}

              {/* Metadata grid */}
              <div className="grid grid-cols-2 sm:grid-cols-3 gap-3 text-xs border border-gray-200 rounded-lg p-3.5 bg-gray-50">
                <div>
                  <div className="text-[11px] text-gray-500">Kind</div>
                  <div className="font-mono font-medium text-gray-900">{activeTask.kind}</div>
                </div>
                <div>
                  <div className="text-[11px] text-gray-500">Arch</div>
                  <div className="font-mono font-medium text-gray-900">{activeTask.arch}</div>
                </div>
                <div>
                  <div className="text-[11px] text-gray-500">Owner</div>
                  <div className="font-mono font-medium text-gray-900">{activeTask.owner}</div>
                </div>
                <div>
                  <div className="text-[11px] text-gray-500">Worker</div>
                  <div className="font-mono font-medium text-gray-900 truncate">
                    {activeTask.worker_name ?? "hub"}
                  </div>
                </div>
                <div>
                  <div className="text-[11px] text-gray-500">Duration</div>
                  <div className="font-mono font-medium text-gray-900">
                    {formatDuration(activeTask.duration_ms)}
                  </div>
                </div>
                <div>
                  <div className="text-[11px] text-gray-500">Created</div>
                  <div className="font-mono text-[11px] text-gray-800">
                    {formatTimestamp(activeTask.created_at)}
                  </div>
                </div>
                {activeTask.started_at && (
                  <div>
                    <div className="text-[11px] text-gray-500">Started</div>
                    <div className="font-mono text-[11px] text-gray-800">
                      {formatTimestamp(activeTask.started_at)}
                    </div>
                  </div>
                )}
                {activeTask.finished_at && (
                  <div>
                    <div className="text-[11px] text-gray-500">Finished</div>
                    <div className="font-mono text-[11px] text-gray-800">
                      {formatTimestamp(activeTask.finished_at)}
                    </div>
                  </div>
                )}
                {activeTask.build_id && (
                  <div className="col-span-2 sm:col-span-1">
                    <div className="text-[11px] text-gray-500">Build</div>
                    <button
                      type="button"
                      onClick={() => onOpenBuild(activeTask.build_id!)}
                      className="inline-flex items-center gap-1 font-mono font-medium text-blue-600 hover:text-blue-700 hover:underline truncate max-w-full"
                    >
                      <span className="truncate">
                        {activeTask.build_nvr ?? activeTask.build_id.slice(0, 8)}
                      </span>
                      <ArrowUpRight className="w-3 h-3 shrink-0" />
                    </button>
                  </div>
                )}
              </div>

              {/* Parent / Subtasks tree */}
              {(detail?.parent || (detail?.children && detail.children.length > 0)) && (
                <div className="space-y-2">
                  <h3 className="text-xs font-semibold text-gray-700 uppercase tracking-wide">
                    Task Tree
                  </h3>
                  <div className="border border-gray-200 rounded-lg divide-y divide-gray-200 bg-white">
                    {detail?.parent && (
                      <button
                        type="button"
                        onClick={() => onSelectTask(detail.parent!.id)}
                        className="w-full px-3.5 py-2.5 flex items-center justify-between gap-2 text-xs hover:bg-gray-50 text-left"
                      >
                        <div className="flex items-center gap-2 min-w-0">
                          <span className="text-[10px] font-mono uppercase text-gray-400">
                            parent
                          </span>
                          <span className="font-mono text-blue-600 font-medium">
                            {detail.parent.method}
                          </span>
                          <span className="font-mono text-gray-600 truncate">
                            {detail.parent.label}
                          </span>
                        </div>
                        <TaskStateBadge state={detail.parent.state} stage={detail.parent.stage} />
                      </button>
                    )}
                    {detail?.children.map((child) => (
                      <button
                        key={child.id}
                        type="button"
                        onClick={() => onSelectTask(child.id)}
                        className="w-full px-3.5 py-2.5 flex items-center justify-between gap-2 text-xs hover:bg-gray-50 text-left"
                      >
                        <div className="flex items-center gap-2 min-w-0">
                          <GitCommitHorizontal className="w-3.5 h-3.5 text-gray-400 shrink-0" />
                          <span className="font-mono text-blue-600 font-medium">
                            {child.method}
                          </span>
                          <span className="font-mono text-gray-600 truncate">{child.label}</span>
                        </div>
                        <div className="flex items-center gap-2 shrink-0">
                          <span className="font-mono text-[11px] text-gray-400">
                            {formatDuration(child.duration_ms)}
                          </span>
                          <TaskStateBadge state={child.state} stage={child.stage} />
                        </div>
                      </button>
                    ))}
                  </div>
                </div>
              )}

              {/* Tabs */}
              <div className="border-b border-gray-200 flex items-center gap-4">
                <button
                  type="button"
                  onClick={() => setTab("logs")}
                  className={`pb-2 text-xs font-medium border-b-2 transition-colors ${
                    tab === "logs"
                      ? "border-blue-600 text-blue-600"
                      : "border-transparent text-gray-500 hover:text-gray-800"
                  }`}
                >
                  Logs ({detail?.logs.length ?? 0})
                </button>
                <button
                  type="button"
                  onClick={() => setTab("details")}
                  className={`pb-2 text-xs font-medium border-b-2 transition-colors ${
                    tab === "details"
                      ? "border-blue-600 text-blue-600"
                      : "border-transparent text-gray-500 hover:text-gray-800"
                  }`}
                >
                  Payload & Result
                </button>
              </div>

              {tab === "logs" && (
                <div className="border border-gray-200 rounded-lg bg-gray-50 overflow-hidden">
                  {loading && !detail ? (
                    <div className="p-4 text-xs text-gray-500 font-mono">Loading logs…</div>
                  ) : detail && detail.logs.length > 0 ? (
                    <pre className="p-3 text-[11px] leading-5 font-mono text-gray-800 overflow-x-auto max-h-[420px] whitespace-pre-wrap break-words">
                      {detail.logs
                        .map((l) => {
                          const prefix = `[${l.stage}]`;
                          const hasPrefix = l.line.trimStart().startsWith(prefix);
                          const errTag = l.stream === "stderr" ? " [err]" : "";
                          return hasPrefix
                            ? `${l.line}`
                            : `${prefix}${errTag} ${l.line}`;
                        })
                        .join("\n")}
                    </pre>
                  ) : (
                    <div className="p-4 text-xs text-gray-500 font-mono">
                      No logs recorded for this task yet.
                    </div>
                  )}
                </div>
              )}

              {tab === "details" && (
                <div className="space-y-4">
                  <div className="space-y-1.5">
                    <div className="text-[11px] font-medium text-gray-500 uppercase">Payload</div>
                    <pre className="p-3 rounded-lg border border-gray-200 bg-gray-50 text-[11px] font-mono text-gray-800 overflow-x-auto">
                      {JSON.stringify(activeTask.payload_json ?? {}, null, 2)}
                    </pre>
                  </div>
                  <div className="space-y-1.5">
                    <div className="text-[11px] font-medium text-gray-500 uppercase">Result</div>
                    <pre className="p-3 rounded-lg border border-gray-200 bg-gray-50 text-[11px] font-mono text-gray-800 overflow-x-auto">
                      {JSON.stringify(activeTask.result_json ?? {}, null, 2)}
                    </pre>
                  </div>
                </div>
              )}
            </>
          )}
        </div>
      </div>
    </div>
  );
}
