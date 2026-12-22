import { useState } from "react";
import { Eye, EyeOff, KeyRound, Lock } from "lucide-react";
import { api } from "../api";
import type { AuthStatus, Principal } from "../types";
import { Modal } from "./Modal";

export function AuthLoginModal({
  authStatus,
  onSuccess,
  onClose,
}: {
  authStatus: AuthStatus | null;
  onSuccess: (principal: Principal) => Promise<void>;
  onClose: () => void;
}) {
  const [token, setToken] = useState("");
  const [showToken, setShowToken] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const ttlDays = Math.max(1, Math.round((authStatus?.session_ttl_secs ?? 604800) / 86400));
  const hasSsoHeader = authStatus?.methods.includes("sso-header") ?? false;
  const hasOidc = authStatus?.methods.includes("oidc") ?? false;

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = token.trim();
    if (!trimmed) {
      setError("Enter an API token to sign in.");
      return;
    }
    setSubmitting(true);
    setError(null);
    try {
      const res = await api.authLogin(trimmed);
      setToken("");
      await onSuccess(res.principal);
      onClose();
    } catch (err) {
      setError((err as Error).message || "Authentication failed");
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <Modal
      title="Sign in to buildit"
      subtitle="Exchange an API token for a browser session cookie"
      onClose={onClose}
    >
      <form onSubmit={handleSubmit} className="space-y-4">
        <div className="space-y-1.5">
          <label
            htmlFor="buildit-login-token"
            className="block text-xs font-medium text-gray-700"
          >
            API Token {hasOidc ? "or OIDC JWT" : ""}
          </label>
          <div className="relative">
            <KeyRound className="w-4 h-4 text-gray-400 absolute left-3 top-1/2 -translate-y-1/2 pointer-events-none" />
            <input
              id="buildit-login-token"
              type={showToken ? "text" : "password"}
              value={token}
              onChange={(e) => setToken(e.target.value)}
              autoComplete="current-password"
              spellCheck={false}
              placeholder="bi_..."
              className="w-full border border-gray-200 rounded-md pl-9 pr-10 py-2 text-xs font-mono text-gray-900 placeholder:text-gray-400 focus:outline-none focus:ring-2 focus:ring-blue-500/20 focus:border-blue-600"
              required
            />
            <button
              type="button"
              onClick={() => setShowToken((v) => !v)}
              aria-label={showToken ? "Hide token" : "Show token"}
              className="absolute right-2 top-1/2 -translate-y-1/2 p-1 rounded text-gray-400 hover:text-gray-700"
            >
              {showToken ? <EyeOff className="w-4 h-4" /> : <Eye className="w-4 h-4" />}
            </button>
          </div>
          <p className="text-[11px] text-gray-500 leading-relaxed">
            Your token is validated by the hub and exchanged for an{" "}
            <span className="font-mono text-gray-700">HttpOnly</span> session cookie valid for{" "}
            {ttlDays} {ttlDays === 1 ? "day" : "days"}. It is never stored in{" "}
            <span className="font-mono text-gray-700">localStorage</span>.
          </p>
        </div>

        {hasSsoHeader && (
          <div className="rounded-md border border-gray-200 bg-gray-50 px-3 py-2 text-[11px] text-gray-600 flex items-start gap-2">
            <Lock className="w-3.5 h-3.5 text-gray-400 shrink-0 mt-0.5" />
            <span>
              Reverse-proxy SSO header authentication is enabled on this hub. Requests forwarded
              through the trusted proxy sign in automatically.
            </span>
          </div>
        )}

        {error && (
          <div
            role="alert"
            className="rounded-md border border-rose-200 bg-rose-50 px-3 py-2 text-xs text-rose-700"
          >
            {error}
          </div>
        )}

        <div className="flex items-center justify-end gap-2 pt-2 border-t border-gray-100">
          <button
            type="button"
            onClick={onClose}
            className="px-3 py-1.5 rounded-md border border-gray-200 bg-white text-xs font-medium text-gray-700 hover:bg-gray-50"
          >
            Cancel
          </button>
          <button
            type="submit"
            disabled={submitting}
            className="px-4 py-1.5 rounded-md bg-blue-600 text-white text-xs font-medium hover:bg-blue-700 disabled:opacity-60"
          >
            {submitting ? "Signing in…" : "Sign in"}
          </button>
        </div>
      </form>
    </Modal>
  );
}
