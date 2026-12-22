import { useCallback, useEffect, useState } from "react";
import { Check, Copy, KeyRound, Plus, Shield, Trash2 } from "lucide-react";
import { api, formatTimestamp } from "../api";
import type { ApiTokenRecord, CreatedApiTokenResponse, Role } from "../types";
import { Modal } from "./Modal";

const ALL_ROLES: { key: Role; label: string; desc: string }[] = [
  { key: "admin", label: "admin", desc: "Full access including token management" },
  { key: "maintainer", label: "maintainer", desc: "Manage packages, tags, targets, webhooks, builds" },
  { key: "builder", label: "builder", desc: "Submit and operate builds / workers" },
  { key: "viewer", label: "viewer", desc: "Read-only access including webhook metadata" },
];

export function ApiTokensModal({
  onClose,
  onNotify,
}: {
  onClose: () => void;
  onNotify: (msg: string) => void;
}) {
  const [tokens, setTokens] = useState<ApiTokenRecord[]>([]);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);

  const [name, setName] = useState("");
  const [selectedRoles, setSelectedRoles] = useState<Role[]>(["maintainer"]);
  const [creating, setCreating] = useState(false);
  const [newlyCreated, setNewlyCreated] = useState<CreatedApiTokenResponse | null>(null);
  const [copied, setCopied] = useState(false);

  const loadTokens = useCallback(async () => {
    setLoading(true);
    setError(null);
    try {
      const list = await api.authTokens();
      setTokens(list);
    } catch (err) {
      setError((err as Error).message);
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    loadTokens();
  }, [loadTokens]);

  const toggleRole = (role: Role) => {
    setSelectedRoles((prev) => {
      if (prev.includes(role)) {
        return prev.length > 1 ? prev.filter((r) => r !== role) : prev;
      }
      return [...prev, role];
    });
  };

  const handleCreate = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = name.trim();
    if (!trimmed) return;
    setCreating(true);
    setError(null);
    try {
      const res = await api.createAuthToken({ name: trimmed, roles: selectedRoles });
      setNewlyCreated(res);
      setCopied(false);
      setName("");
      setSelectedRoles(["maintainer"]);
      await loadTokens();
      onNotify(`Created API token ${res.name}`);
    } catch (err) {
      setError((err as Error).message);
    } finally {
      setCreating(false);
    }
  };

  const handleCopy = async (raw: string) => {
    try {
      await navigator.clipboard.writeText(raw);
      setCopied(true);
      setTimeout(() => setCopied(false), 2000);
      onNotify("Copied API token to clipboard");
    } catch {
      onNotify("Copy failed — select and copy manually");
    }
  };

  const handleRevoke = async (tok: ApiTokenRecord) => {
    try {
      await api.deleteAuthToken(tok.id);
      if (newlyCreated?.id === tok.id) setNewlyCreated(null);
      await loadTokens();
      onNotify(`Revoked API token ${tok.name}`);
    } catch (err) {
      setError((err as Error).message);
    }
  };

  return (
    <Modal
      title="API Tokens"
      subtitle="Manage Bearer tokens for CLI, CI automation, and Web UI sign-in"
      size="lg"
      onClose={onClose}
    >
      <div className="space-y-5">
        {newlyCreated && (
          <div className="rounded-lg border border-blue-200 bg-blue-50/50 p-3.5 space-y-2">
            <div className="flex items-center justify-between gap-2">
              <span className="text-xs font-semibold text-blue-900">
                Token created: {newlyCreated.name}
              </span>
              <span className="text-[11px] text-blue-700">Shown once — copy it now</span>
            </div>
            <div className="flex items-center gap-2">
              <code className="flex-1 min-w-0 px-2.5 py-1.5 rounded border border-blue-200 bg-white font-mono text-xs text-gray-900 break-all select-all">
                {newlyCreated.token}
              </code>
              <button
                type="button"
                onClick={() => handleCopy(newlyCreated.token)}
                className="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-md border border-blue-200 bg-white text-xs font-medium text-blue-700 hover:bg-blue-50 shrink-0"
              >
                {copied ? <Check className="w-3.5 h-3.5 text-emerald-600" /> : <Copy className="w-3.5 h-3.5" />}
                {copied ? "Copied" : "Copy"}
              </button>
            </div>
          </div>
        )}

        <form
          onSubmit={handleCreate}
          className="rounded-lg border border-gray-200 bg-gray-50 p-3.5 space-y-3"
        >
          <div className="text-xs font-semibold text-gray-800 flex items-center gap-1.5">
            <Plus className="w-3.5 h-3.5 text-blue-600" />
            Issue New Token
          </div>
          <div className="flex flex-col sm:flex-row gap-2">
            <input
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="Token name (e.g. ci-release, alice-laptop)"
              className="flex-1 border border-gray-200 rounded-md px-3 py-1.5 text-xs bg-white text-gray-900 focus:outline-none focus:border-blue-600"
              required
            />
            <button
              type="submit"
              disabled={creating}
              className="px-3.5 py-1.5 rounded-md bg-blue-600 text-white text-xs font-medium hover:bg-blue-700 disabled:opacity-60 shrink-0"
            >
              {creating ? "Creating…" : "Create Token"}
            </button>
          </div>
          <div className="flex flex-wrap gap-2">
            {ALL_ROLES.map((r) => {
              const checked = selectedRoles.includes(r.key);
              return (
                <label
                  key={r.key}
                  title={r.desc}
                  className={`inline-flex items-center gap-1.5 px-2.5 py-1 rounded-md border text-xs cursor-pointer transition-colors ${
                    checked
                      ? "bg-blue-50 border-blue-200 text-blue-700 font-medium"
                      : "bg-white border-gray-200 text-gray-600 hover:bg-gray-100"
                  }`}
                >
                  <input
                    type="checkbox"
                    checked={checked}
                    onChange={() => toggleRole(r.key)}
                    className="sr-only"
                  />
                  <span className="font-mono">{r.label}</span>
                </label>
              );
            })}
          </div>
        </form>

        {error && (
          <div
            role="alert"
            className="rounded-md border border-rose-200 bg-rose-50 px-3 py-2 text-xs text-rose-700"
          >
            {error}
          </div>
        )}

        <div className="border border-gray-200 rounded-lg overflow-hidden bg-white">
          <div className="px-3.5 py-2.5 border-b border-gray-200 bg-gray-50 flex items-center justify-between text-xs">
            <span className="font-semibold text-gray-700">Active Tokens ({tokens.length})</span>
            <span className="text-[11px] text-gray-500">
              Revoking a token also terminates web sessions created from it
            </span>
          </div>
          {loading ? (
            <div className="px-3.5 py-4 text-xs text-gray-500">Loading tokens…</div>
          ) : tokens.length === 0 ? (
            <div className="px-3.5 py-4 text-xs text-gray-500">No API tokens found.</div>
          ) : (
            <div className="divide-y divide-gray-200">
              {tokens.map((tok) => (
                <div
                  key={tok.id}
                  className="px-3.5 py-2.5 flex flex-col sm:flex-row sm:items-center justify-between gap-2 text-xs"
                >
                  <div className="min-w-0 space-y-0.5">
                    <div className="flex flex-wrap items-center gap-2">
                      <KeyRound className="w-3.5 h-3.5 text-gray-400 shrink-0" />
                      <span className="font-medium text-gray-900">{tok.name}</span>
                      <span className="font-mono text-[11px] px-1.5 py-0.5 rounded bg-gray-100 text-gray-700">
                        {tok.token_prefix}…
                      </span>
                      {tok.is_bootstrap && (
                        <span className="inline-flex items-center gap-1 px-1.5 py-0.5 rounded bg-blue-50 text-blue-700 border border-blue-200 text-[10px] font-medium">
                          <Shield className="w-2.5 h-2.5" />
                          bootstrap (env)
                        </span>
                      )}
                    </div>
                    <div className="text-[11px] text-gray-500 font-mono">
                      owner: {tok.owner} · created: {formatTimestamp(tok.created_at)}
                    </div>
                  </div>
                  <div className="flex items-center gap-2 shrink-0">
                    <div className="flex flex-wrap gap-1">
                      {tok.roles.map((r) => (
                        <span
                          key={r}
                          className="font-mono text-[10px] px-1.5 py-0.5 rounded border border-gray-200 bg-gray-50 text-gray-700"
                        >
                          {r}
                        </span>
                      ))}
                    </div>
                    {!tok.is_bootstrap && (
                      <button
                        type="button"
                        onClick={() => handleRevoke(tok)}
                        className="inline-flex items-center gap-1 px-2 py-1 rounded border border-gray-200 text-rose-600 hover:bg-rose-50"
                        title="Revoke token"
                      >
                        <Trash2 className="w-3 h-3" />
                        Revoke
                      </button>
                    )}
                  </div>
                </div>
              ))}
            </div>
          )}
        </div>
      </div>
    </Modal>
  );
}
