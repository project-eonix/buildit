import { useEffect, useState } from "react";
import { Check, Copy, Lock, Pencil, Power, Trash2, X } from "lucide-react";
import { api, formatTimestamp } from "../api";
import type { AuditLogEntry, TargetRecord, WebhookRecord, WorkerRecord } from "../types";

export function WorkersHooksView({
  workers,
  webhooks,
  targets,
  audit,
  webhooksLocked = false,
  canManageWebhooks = true,
  onRequestSignIn,
  onRefresh,
  onNotify,
}: {
  workers: WorkerRecord[];
  webhooks: WebhookRecord[];
  targets: TargetRecord[];
  audit: AuditLogEntry[];
  webhooksLocked?: boolean;
  canManageWebhooks?: boolean;
  onRequestSignIn?: () => void;
  onRefresh: () => void;
  onNotify: (m: string) => void;
}) {
  const [editingId, setEditingId] = useState<string | null>(null);
  const [name, setName] = useState("");
  const [provider, setProvider] = useState("github");
  const [repoUrl, setRepoUrl] = useState("");
  const [packageName, setPackageName] = useState("");
  const [apiBaseUrl, setApiBaseUrl] = useState("");
  const [branchPattern, setBranchPattern] = useState("main");
  const [targetName, setTargetName] = useState("");
  const [secret, setSecret] = useState("");
  const [statusToken, setStatusToken] = useState("");
  const [clearStatusToken, setClearStatusToken] = useState(false);
  const [scratchOnPr, setScratchOnPr] = useState(true);
  const [scratchOnPush, setScratchOnPush] = useState(true);
  const [copiedId, setCopiedId] = useState<string | null>(null);

  useEffect(() => {
    if (targets.length > 0 && !targets.some((t) => t.name === targetName)) {
      setTargetName(targets[0].name);
    }
  }, [targets, targetName]);

  const resetForm = () => {
    setEditingId(null);
    setName("");
    setProvider("github");
    setRepoUrl("");
    setPackageName("");
    setApiBaseUrl("");
    setBranchPattern("main");
    setSecret("");
    setStatusToken("");
    setClearStatusToken(false);
    setScratchOnPr(true);
    setScratchOnPush(true);
    if (targets.length > 0) setTargetName(targets[0].name);
  };

  const startEdit = (wh: WebhookRecord) => {
    setEditingId(wh.id);
    setName(wh.name);
    setProvider(wh.provider);
    setRepoUrl(wh.repo_url);
    setPackageName(wh.package_name ?? "");
    setApiBaseUrl(wh.api_base_url ?? "");
    setBranchPattern(wh.branch_pattern);
    setTargetName(wh.target_name);
    setSecret("");
    setStatusToken("");
    setClearStatusToken(false);
    setScratchOnPr(wh.scratch_on_pr);
    setScratchOnPush(wh.scratch_on_push);
  };

  const handleSubmitWebhook = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!targetName) {
      onNotify("Select a target first");
      return;
    }
    try {
      if (editingId) {
        await api.updateWebhook(editingId, {
          name: name.trim(),
          provider,
          repo_url: repoUrl.trim(),
          package_name: packageName.trim(),
          api_base_url: apiBaseUrl.trim(),
          branch_pattern: branchPattern.trim() || "*",
          target_name: targetName,
          ...(secret.trim() ? { secret: secret.trim() } : {}),
          ...(clearStatusToken
            ? { clear_status_token: true }
            : statusToken.trim()
              ? { status_token: statusToken.trim() }
              : {}),
          scratch_on_pr: scratchOnPr,
          scratch_on_push: scratchOnPush,
        });
        onNotify("Webhook updated");
      } else {
        await api.createWebhook({
          name: name.trim(),
          provider,
          repo_url: repoUrl.trim(),
          package_name: packageName.trim() || null,
          api_base_url: apiBaseUrl.trim() || null,
          branch_pattern: branchPattern.trim() || "*",
          target_name: targetName,
          secret: secret.trim(),
          status_token: statusToken.trim() || null,
          scratch_on_pr: scratchOnPr,
          scratch_on_push: scratchOnPush,
        });
        onNotify("Webhook created");
      }
      resetForm();
      onRefresh();
    } catch (err) {
      onNotify((err as Error).message);
    }
  };

  const handleCopyCallback = async (wh: WebhookRecord) => {
    const origin = typeof window !== "undefined" ? window.location.origin : "";
    const fullUrl = `${origin}${wh.callback_path || `/api/v1/webhooks/${wh.provider}/${wh.id}`}`;
    try {
      await navigator.clipboard.writeText(fullUrl);
      setCopiedId(wh.id);
      setTimeout(() => setCopiedId((prev) => (prev === wh.id ? null : prev)), 2000);
      onNotify("Copied webhook callback URL");
    } catch {
      onNotify(fullUrl);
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

      {webhooksLocked ? (
        <div className="border border-gray-200 rounded-lg p-5 bg-white flex flex-col sm:flex-row sm:items-center justify-between gap-4">
          <div className="space-y-1">
            <div className="flex items-center gap-2">
              <Lock className="w-4 h-4 text-gray-400" />
              <h3 className="text-sm font-semibold text-gray-900">
                Webhooks (GitHub / GitLab / Gitea)
              </h3>
              <span className="px-2 py-0.5 rounded-full text-[11px] bg-gray-100 text-gray-600 border border-gray-200">
                Sign in required
              </span>
            </div>
            <p className="text-xs text-gray-500">
              Webhook rules and callback settings are protected in read-only mode. Sign in to view
              or manage webhooks.
            </p>
          </div>
          {onRequestSignIn && (
            <button
              type="button"
              onClick={onRequestSignIn}
              className="px-3.5 py-1.5 rounded-md bg-blue-600 text-white text-xs font-medium hover:bg-blue-700 shrink-0 self-start sm:self-center"
            >
              Sign in
            </button>
          )}
        </div>
      ) : (
      <form
        onSubmit={handleSubmitWebhook}
        className="border border-gray-200 rounded-lg p-4 sm:p-5 bg-white space-y-3"
      >
        <div className="flex items-center justify-between gap-2">
          <h3 className="text-sm font-semibold">
            {editingId ? "Edit Webhook" : "Webhooks (GitHub / GitLab / Gitea)"}
          </h3>
          {!canManageWebhooks && (
            <span className="text-[11px] text-gray-500">
              Maintainer or Admin role required to modify webhooks
            </span>
          )}
          {editingId && (
            <button
              type="button"
              onClick={resetForm}
              className="inline-flex items-center gap-1 text-xs text-gray-500 hover:text-gray-800"
            >
              <X className="w-3.5 h-3.5" />
              Cancel edit
            </button>
          )}
        </div>
        {canManageWebhooks && (
        <>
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
            value={packageName}
            onChange={(e) => setPackageName(e.target.value)}
            className="border border-gray-200 rounded-md px-3 py-1.5 text-xs font-mono"
            placeholder="Package name override (optional)"
          />
          <input
            value={branchPattern}
            onChange={(e) => setBranchPattern(e.target.value)}
            className="border border-gray-200 rounded-md px-3 py-1.5 text-xs font-mono"
            placeholder="Branches (e.g. main,release/*)"
          />
          <input
            type="password"
            value={secret}
            onChange={(e) => setSecret(e.target.value)}
            className="border border-gray-200 rounded-md px-3 py-1.5 text-xs font-mono"
            placeholder={
              editingId ? "Signing secret (leave blank to keep)" : "Webhook signing secret"
            }
            required={!editingId}
          />
          <input
            type="password"
            value={statusToken}
            onChange={(e) => {
              setStatusToken(e.target.value);
              if (e.target.value) setClearStatusToken(false);
            }}
            className="border border-gray-200 rounded-md px-3 py-1.5 text-xs font-mono"
            placeholder={
              editingId
                ? "Status write-back token (optional)"
                : "Status write-back token (optional)"
            }
            disabled={clearStatusToken}
          />
          <input
            value={apiBaseUrl}
            onChange={(e) => setApiBaseUrl(e.target.value)}
            className="border border-gray-200 rounded-md px-3 py-1.5 text-xs font-mono"
            placeholder="VCS API base URL (self-hosted, optional)"
          />
        </div>
        <div className="flex flex-wrap items-center justify-between gap-3 pt-1">
          <div className="flex flex-wrap items-center gap-4 text-xs text-gray-700">
            <label className="inline-flex items-center gap-2">
              <input
                type="checkbox"
                checked={scratchOnPr}
                onChange={(e) => setScratchOnPr(e.target.checked)}
              />
              Scratch builds on PR/MR
            </label>
            <label className="inline-flex items-center gap-2">
              <input
                type="checkbox"
                checked={scratchOnPush}
                onChange={(e) => setScratchOnPush(e.target.checked)}
              />
              Scratch builds on push/tag
            </label>
            {editingId && (
              <label className="inline-flex items-center gap-2 text-rose-600">
                <input
                  type="checkbox"
                  checked={clearStatusToken}
                  onChange={(e) => {
                    setClearStatusToken(e.target.checked);
                    if (e.target.checked) setStatusToken("");
                  }}
                />
                Clear saved status token
              </label>
            )}
          </div>
          <button
            type="submit"
            disabled={targets.length === 0}
            className="px-3.5 py-1.5 rounded-md bg-blue-600 text-white text-xs font-medium hover:bg-blue-700 disabled:opacity-60"
          >
            {editingId ? "Save Changes" : "Add Webhook"}
          </button>
        </div>
        </>
        )}

        {webhooks.length === 0 && !canManageWebhooks && (
          <div className="text-xs text-gray-500">No webhook rules configured.</div>
        )}

        {webhooks.length > 0 && (
          <div className="space-y-2 pt-3 border-t border-gray-100">
            {webhooks.map((wh) => {
              const path = wh.callback_path || `/api/v1/webhooks/${wh.provider}/${wh.id}`;
              return (
                <div
                  key={wh.id}
                  className="rounded-md border border-gray-200 bg-gray-50 p-3 text-xs space-y-1.5"
                >
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div className="flex flex-wrap items-center gap-2 min-w-0">
                      <span className="font-semibold text-gray-900">{wh.name}</span>
                      <span className="font-mono px-1.5 py-0.5 rounded bg-white border border-gray-200 text-gray-700">
                        {wh.provider}
                      </span>
                      <span
                        className={`px-1.5 py-0.5 rounded-full border ${
                          wh.enabled
                            ? "bg-emerald-50 text-emerald-700 border-emerald-200"
                            : "bg-gray-100 text-gray-500 border-gray-200"
                        }`}
                      >
                        {wh.enabled ? "enabled" : "disabled"}
                      </span>
                      {wh.has_status_token && (
                        <span className="px-1.5 py-0.5 rounded bg-blue-50 text-blue-700 border border-blue-200">
                          status write-back
                        </span>
                      )}
                      {wh.package_name && (
                        <span className="font-mono px-1.5 py-0.5 rounded bg-white border border-gray-200 text-gray-600">
                          pkg: {wh.package_name}
                        </span>
                      )}
                    </div>
                    <div className="flex items-center gap-1.5 shrink-0">
                      <button
                        type="button"
                        onClick={() => handleCopyCallback(wh)}
                        className="inline-flex items-center gap-1 px-2 py-1 rounded border border-gray-200 bg-white text-gray-700 hover:bg-gray-100"
                        title="Copy full callback URL"
                      >
                        {copiedId === wh.id ? (
                          <Check className="w-3 h-3 text-emerald-600" />
                        ) : (
                          <Copy className="w-3 h-3" />
                        )}
                        URL
                      </button>
                      {canManageWebhooks && (
                        <>
                      <button
                        type="button"
                        onClick={async () => {
                          try {
                            await api.updateWebhook(wh.id, { enabled: !wh.enabled });
                            onNotify(wh.enabled ? "Webhook disabled" : "Webhook enabled");
                            onRefresh();
                          } catch (err) {
                            onNotify((err as Error).message);
                          }
                        }}
                        className="inline-flex items-center gap-1 px-2 py-1 rounded border border-gray-200 bg-white text-gray-700 hover:bg-gray-100"
                        title={wh.enabled ? "Disable webhook" : "Enable webhook"}
                      >
                        <Power className="w-3 h-3" />
                      </button>
                      <button
                        type="button"
                        onClick={() => startEdit(wh)}
                        className="inline-flex items-center gap-1 px-2 py-1 rounded border border-gray-200 bg-white text-gray-700 hover:bg-gray-100"
                        title="Edit webhook"
                      >
                        <Pencil className="w-3 h-3" />
                      </button>
                      <button
                        type="button"
                        onClick={async () => {
                          try {
                            await api.deleteWebhook(wh.id);
                            if (editingId === wh.id) resetForm();
                            onNotify(`Deleted webhook ${wh.name}`);
                            onRefresh();
                          } catch (err) {
                            onNotify((err as Error).message);
                          }
                        }}
                        className="inline-flex items-center gap-1 px-2 py-1 rounded border border-gray-200 bg-white text-rose-600 hover:bg-rose-50"
                        title="Delete webhook"
                      >
                        <Trash2 className="w-3 h-3" />
                      </button>
                        </>
                      )}
                    </div>
                  </div>
                  <div className="font-mono text-gray-600 break-all">
                    POST {path} → {wh.target_name} ({wh.branch_pattern})
                  </div>
                  <div className="text-[11px] text-gray-500 font-mono break-all">
                    {wh.repo_url}
                    {wh.api_base_url ? ` · api: ${wh.api_base_url}` : ""} · PR:{" "}
                    {wh.scratch_on_pr ? "scratch" : "formal"} · push/tag:{" "}
                    {wh.scratch_on_push ? "scratch" : "formal"}
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </form>
      )}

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
