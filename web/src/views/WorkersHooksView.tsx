import { useEffect, useState } from "react";
import { Trash2 } from "lucide-react";
import { api, formatTimestamp } from "../api";
import type { AuditLogEntry, TargetRecord, WebhookRecord, WorkerRecord } from "../types";

export function WorkersHooksView({
  workers,
  webhooks,
  targets,
  audit,
  onRefresh,
  onNotify,
}: {
  workers: WorkerRecord[];
  webhooks: WebhookRecord[];
  targets: TargetRecord[];
  audit: AuditLogEntry[];
  onRefresh: () => void;
  onNotify: (m: string) => void;
}) {
  const [name, setName] = useState("");
  const [provider, setProvider] = useState("github");
  const [repoUrl, setRepoUrl] = useState("");
  const [branchPattern, setBranchPattern] = useState("main");
  const [targetName, setTargetName] = useState("");
  const [secret, setSecret] = useState("");
  const [scratchOnPr, setScratchOnPr] = useState(true);

  useEffect(() => {
    if (targets.length > 0 && !targets.some((t) => t.name === targetName)) {
      setTargetName(targets[0].name);
    }
  }, [targets, targetName]);

  const handleAddWebhook = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!targetName) {
      onNotify("Select a target first");
      return;
    }
    try {
      await api.createWebhook({
        name: name.trim(),
        provider,
        repo_url: repoUrl.trim(),
        branch_pattern: branchPattern.trim() || "main",
        target_name: targetName,
        secret: secret.trim(),
        scratch_on_pr: scratchOnPr,
      });
      setName("");
      setRepoUrl("");
      setSecret("");
      onNotify("Webhook created");
      onRefresh();
    } catch (err) {
      onNotify((err as Error).message);
    }
  };

  return (
    <div className="space-y-6">
      <div className="border border-gray-200 rounded-lg overflow-hidden bg-white">
        <div className="px-4 sm:px-5 py-3 border-b border-gray-200 text-sm font-semibold">
          Multi-Arch Workers ({workers.length})
        </div>
        <div className="divide-y divide-gray-200">
          {workers.length === 0 ? (
            <div className="px-4 sm:px-5 py-4 text-xs text-gray-500">
              No worker nodes registered yet.
            </div>
          ) : (
            workers.map((w) => (
              <div
                key={w.id}
                className="px-4 sm:px-5 py-3 flex flex-col sm:flex-row sm:items-center justify-between gap-2 text-xs"
              >
                <div className="min-w-0">
                  <div className="font-mono font-medium text-gray-900 break-all">{w.name}</div>
                  <div className="text-gray-500">
                    runtime: {w.runtime_kind} · concurrency: {w.concurrency} · active:{" "}
                    {w.active_tasks}
                  </div>
                  <div className="font-mono text-[11px] text-gray-400 mt-0.5">
                    last heartbeat: {formatTimestamp(w.last_heartbeat_at)}
                  </div>
                </div>
                <div className="flex flex-wrap items-center gap-2 shrink-0">
                  <span className="font-mono px-2 py-0.5 rounded bg-gray-100 text-gray-700">
                    {w.arch}
                  </span>
                  <span
                    className={`px-2 py-0.5 rounded-full border ${
                      w.status === "online"
                        ? "bg-emerald-50 text-emerald-700 border-emerald-200"
                        : "bg-gray-100 text-gray-600 border-gray-200"
                    }`}
                  >
                    {w.status}
                  </span>
                  {w.status !== "online" && (
                    <button
                      type="button"
                      onClick={async () => {
                        try {
                          await api.deleteWorker(w.id);
                          onNotify(`Removed offline worker ${w.name}`);
                          onRefresh();
                        } catch (err) {
                          onNotify((err as Error).message);
                        }
                      }}
                      className="inline-flex items-center gap-1 px-2 py-0.5 rounded border border-gray-200 text-rose-600 hover:bg-rose-50"
                      title="Remove offline worker"
                    >
                      <Trash2 className="w-3 h-3" />
                      Remove
                    </button>
                  )}
                </div>
              </div>
            ))
          )}
        </div>
      </div>

      <form
        onSubmit={handleAddWebhook}
        className="border border-gray-200 rounded-lg p-4 sm:p-5 bg-white space-y-3"
      >
        <h3 className="text-sm font-semibold">Webhooks (GitHub / GitLab / Gitea)</h3>
        <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-3 gap-3">
          <input
            value={name}
            onChange={(e) => setName(e.target.value)}
            className="border border-gray-200 rounded-md px-3 py-1.5 text-xs"
            placeholder="Webhook name"
            required
          />
          <select
            value={provider}
            onChange={(e) => setProvider(e.target.value)}
            className="border border-gray-200 rounded-md px-3 py-1.5 text-xs bg-white font-mono"
          >
            <option value="github">github</option>
            <option value="gitlab">gitlab</option>
            <option value="gitea">gitea</option>
          </select>
          <select
            value={targetName}
            onChange={(e) => setTargetName(e.target.value)}
            className="border border-gray-200 rounded-md px-3 py-1.5 text-xs bg-white font-mono"
            required
          >
            {targets.length === 0 && <option value="">No targets</option>}
            {targets.map((t) => (
              <option key={t.id} value={t.name}>
                {t.name}
              </option>
            ))}
          </select>
          <input
            value={repoUrl}
            onChange={(e) => setRepoUrl(e.target.value)}
            className="border border-gray-200 rounded-md px-3 py-1.5 text-xs font-mono"
            placeholder="https://git.example.com/org/repo"
            required
          />
          <input
            value={branchPattern}
            onChange={(e) => setBranchPattern(e.target.value)}
            className="border border-gray-200 rounded-md px-3 py-1.5 text-xs font-mono"
            placeholder="Branch pattern (e.g. main)"
          />
          <input
            type="password"
            value={secret}
            onChange={(e) => setSecret(e.target.value)}
            className="border border-gray-200 rounded-md px-3 py-1.5 text-xs font-mono"
            placeholder="Webhook signing secret"
            required
          />
        </div>
        <div className="flex flex-wrap items-center justify-between gap-3">
          <label className="inline-flex items-center gap-2 text-xs text-gray-700">
            <input
              type="checkbox"
              checked={scratchOnPr}
              onChange={(e) => setScratchOnPr(e.target.checked)}
            />
            Run scratch builds on pull/merge requests
          </label>
          <button
            type="submit"
            disabled={targets.length === 0}
            className="px-3.5 py-1.5 rounded-md bg-blue-600 text-white text-xs font-medium hover:bg-blue-700 disabled:opacity-60"
          >
            Add Webhook
          </button>
        </div>
        {webhooks.length > 0 && (
          <div className="space-y-1.5 pt-2">
            {webhooks.map((wh) => (
              <div
                key={wh.id}
                className="text-xs font-mono text-gray-600 bg-gray-50 p-2.5 rounded border border-gray-200 break-all"
              >
                POST /api/v1/webhooks/{wh.provider}/{wh.id} → {wh.target_name} ({wh.branch_pattern})
              </div>
            ))}
          </div>
        )}
      </form>

      <div className="border border-gray-200 rounded-lg overflow-hidden bg-white">
        <div className="px-4 sm:px-5 py-3 border-b border-gray-200 text-sm font-semibold">
          Audit Log
        </div>
        <div className="divide-y divide-gray-200 max-h-64 overflow-y-auto">
          {audit.length === 0 ? (
            <div className="px-4 sm:px-5 py-3 text-xs text-gray-500">No audit events yet.</div>
          ) : (
            audit.map((a) => (
              <div
                key={a.id}
                className="px-4 sm:px-5 py-2.5 text-xs flex flex-col sm:flex-row sm:items-center justify-between gap-1"
              >
                <span className="font-mono text-gray-700 break-all">
                  {a.actor} · {a.action} · {a.resource_id}
                </span>
                <span className="text-gray-400 shrink-0">
                  {new Date(a.created_at).toLocaleTimeString()}
                </span>
              </div>
            ))
          )}
        </div>
      </div>
    </div>
  );
}
