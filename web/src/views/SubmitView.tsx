import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Lock } from "lucide-react";
import { api } from "../api";
import type { BuildRecord, PackageSummary, SubmitPrefill, TargetRecord } from "../types";

export function SubmitView({
  targets,
  packages,
  prefill,
  readOnlyAuth = false,
  onRequestSignIn,
  onSubmitted,
  onNotify,
}: {
  targets: TargetRecord[];
  packages: PackageSummary[];
  prefill?: SubmitPrefill | null;
  readOnlyAuth?: boolean;
  onRequestSignIn?: () => void;
  onSubmitted: (b: BuildRecord) => Promise<void>;
  onNotify: (m: string) => void;
}) {
  const [mode, setMode] = useState<"git" | "upload">("git");
  const [targetName, setTargetName] = useState("");
  const [packageName, setPackageName] = useState("");
  const [nvr, setNvr] = useState("");
  const [sourceUri, setSourceUri] = useState("");
  const [sourceRef, setSourceRef] = useState("main");
  const [deps, setDeps] = useState("");
  const [selectedArches, setSelectedArches] = useState<string[]>([]);
  const [compileCacheMode, setCompileCacheMode] = useState<"strict" | "fast">("strict");
  const [isScratch, setIsScratch] = useState(false);
  const [file, setFile] = useState<File | null>(null);
  const [submitting, setSubmitting] = useState(false);

  const lastPrefillRef = useRef<number | null>(null);

  useEffect(() => {
    if (targets.length > 0 && !targets.some((t) => t.name === targetName)) {
      setTargetName(targets[0].name);
      setSelectedArches([]);
    }
  }, [targets, targetName]);

  const activeTarget = useMemo(
    () => targets.find((t) => t.name === targetName) ?? null,
    [targets, targetName]
  );

  const pickPackage = useCallback(
    (pkgName: string) => {
      const found = packages.find((p) => p.name === pkgName);
      setPackageName(pkgName);
      if (found) {
        if (found.upstream_repo_url) setSourceUri(found.upstream_repo_url);
        if (found.default_ref) setSourceRef(found.default_ref);
      }
    },
    [packages]
  );

  useEffect(() => {
    if (!prefill || lastPrefillRef.current === prefill.nonce) return;
    if (prefill.targetName && targets.some((t) => t.name === prefill.targetName)) {
      setTargetName(prefill.targetName);
      setSelectedArches([]);
    }
    if (prefill.packageName) {
      pickPackage(prefill.packageName);
    }
    lastPrefillRef.current = prefill.nonce;
  }, [prefill, targets, pickPackage]);

  const toggleArch = (arch: string) => {
    setSelectedArches((prev) =>
      prev.includes(arch) ? prev.filter((a) => a !== arch) : [...prev, arch]
    );
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!targetName) {
      onNotify("Select a build target first");
      return;
    }
    setSubmitting(true);
    try {
      if (mode === "git") {
        const b = await api.submitBuild({
          target_name: targetName,
          package_name: packageName.trim(),
          nvr: nvr.trim(),
          source_uri: sourceUri.trim(),
          source_ref: sourceRef.trim() || "main",
          arches: selectedArches,
          build_deps: deps
            .split(",")
            .map((s) => s.trim())
            .filter(Boolean),
          is_scratch: isScratch,
          compile_cache_mode: compileCacheMode,
        });
        await onSubmitted(b);
      } else {
        if (!file) {
          onNotify("Please select a source package archive");
          return;
        }
        const fd = new FormData();
        fd.append("target_name", targetName);
        fd.append("package_name", packageName.trim());
        fd.append("nvr", nvr.trim());
        fd.append("is_scratch", String(isScratch));
        fd.append("file", file);
        const b = await api.uploadBuild(fd);
        await onSubmitted(b);
      }
    } catch (err) {
      onNotify((err as Error).message);
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="max-w-2xl border border-gray-200 rounded-lg p-4 sm:p-6 bg-white space-y-5">
      {readOnlyAuth && (
        <div className="rounded-md border border-gray-200 bg-gray-50 px-3.5 py-2.5 flex flex-col sm:flex-row sm:items-center justify-between gap-2 text-xs">
          <div className="flex items-center gap-2 text-gray-700">
            <Lock className="w-3.5 h-3.5 text-gray-400 shrink-0" />
            <span>Read-only mode — sign in to submit builds.</span>
          </div>
          {onRequestSignIn && (
            <button
              type="button"
              onClick={onRequestSignIn}
              className="px-3 py-1 rounded-md bg-blue-600 text-white font-medium hover:bg-blue-700 self-start sm:self-center shrink-0"
            >
              Sign in
            </button>
          )}
        </div>
      )}
      <div className="flex flex-wrap gap-2 border-b border-gray-200 pb-3">
        {(["git", "upload"] as const).map((m) => (
          <button
            key={m}
            type="button"
            onClick={() => setMode(m)}
            className={`px-3 py-1.5 text-xs font-medium rounded-md ${
              mode === m ? "bg-blue-50 text-blue-700" : "text-gray-600 hover:bg-gray-50"
            }`}
          >
            {m === "git" ? "Git Repository" : "Upload Source Archive"}
          </button>
        ))}
      </div>

      <form onSubmit={handleSubmit} className="space-y-4">
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
          <label className="block text-xs font-medium text-gray-700">
            Target
            <select
              value={targetName}
              onChange={(e) => {
                setTargetName(e.target.value);
                setSelectedArches([]);
              }}
              className="mt-1 w-full border border-gray-200 rounded-md px-3 py-2 text-sm bg-white font-mono"
              required
            >
              {targets.length === 0 && <option value="">No targets configured</option>}
              {targets.map((t) => (
                <option key={t.id} value={t.name}>
                  {t.name} ({t.distro_profile_id})
                </option>
              ))}
            </select>
          </label>
          <label className="block text-xs font-medium text-gray-700">
            Registered Package (quick fill)
            <select
              value={packages.some((p) => p.name === packageName) ? packageName : ""}
              onChange={(e) => pickPackage(e.target.value)}
              className="mt-1 w-full border border-gray-200 rounded-md px-3 py-2 text-sm bg-white"
            >
              <option value="">Custom package...</option>
              {packages.map((p) => (
                <option key={p.id} value={p.name}>
                  {p.name}
                </option>
              ))}
            </select>
          </label>
        </div>

        <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
          <label className="block text-xs font-medium text-gray-700">
            Package Name
            <input
              value={packageName}
              onChange={(e) => setPackageName(e.target.value)}
              placeholder="e.g. my-package"
              className="mt-1 w-full border border-gray-200 rounded-md px-3 py-2 text-sm font-mono"
              required
            />
          </label>
          <label className="block text-xs font-medium text-gray-700">
            NVR (Name-Version-Release)
            <input
              value={nvr}
              onChange={(e) => setNvr(e.target.value)}
              placeholder="e.g. my-package-1.0.0-1"
              className="mt-1 w-full border border-gray-200 rounded-md px-3 py-2 text-sm font-mono"
              required
            />
          </label>
        </div>

        {mode === "git" ? (
          <>
            <label className="block text-xs font-medium text-gray-700">
              Git URL
              <input
                value={sourceUri}
                onChange={(e) => setSourceUri(e.target.value)}
                placeholder="https://git.example.com/org/repo.git"
                className="mt-1 w-full border border-gray-200 rounded-md px-3 py-2 text-sm font-mono"
                required
              />
            </label>
            <div className="grid grid-cols-1 sm:grid-cols-2 gap-4">
              <label className="block text-xs font-medium text-gray-700">
                Branch / Tag / Commit
                <input
                  value={sourceRef}
                  onChange={(e) => setSourceRef(e.target.value)}
                  placeholder="main"
                  className="mt-1 w-full border border-gray-200 rounded-md px-3 py-2 text-sm font-mono"
                />
              </label>
              <label className="block text-xs font-medium text-gray-700">
                Extra Build Deps (comma separated)
                <input
                  value={deps}
                  onChange={(e) => setDeps(e.target.value)}
                  placeholder="optional; auto-parsed in Stage 0"
                  className="mt-1 w-full border border-gray-200 rounded-md px-3 py-2 text-sm font-mono"
                />
              </label>
            </div>

            {activeTarget && activeTarget.enabled_arches.length > 0 && (
              <div className="space-y-1.5">
                <div className="text-xs font-medium text-gray-700">
                  Target Architectures{" "}
                  <span className="font-normal text-gray-400">
                    (leave unchecked for all target defaults)
                  </span>
                </div>
                <div className="flex flex-wrap gap-2">
                  {activeTarget.enabled_arches.map((arch) => {
                    const checked = selectedArches.includes(arch);
                    return (
                      <label
                        key={arch}
                        className={`inline-flex items-center gap-1.5 px-2.5 py-1 rounded-md border text-xs font-mono cursor-pointer ${
                          checked
                            ? "border-blue-200 bg-blue-50 text-blue-700"
                            : "border-gray-200 bg-white text-gray-600 hover:bg-gray-50"
                        }`}
                      >
                        <input
                          type="checkbox"
                          checked={checked}
                          onChange={() => toggleArch(arch)}
                          className="sr-only"
                        />
                        {arch}
                      </label>
                    );
                  })}
                </div>
              </div>
            )}

            <label className="block text-xs font-medium text-gray-700">
              Compile Cache Mode
              <select
                value={compileCacheMode}
                onChange={(e) => setCompileCacheMode(e.target.value as "strict" | "fast")}
                className="mt-1 w-full sm:w-64 border border-gray-200 rounded-md px-3 py-2 text-sm bg-white"
              >
                <option value="strict">strict (reproducible, no shared compile cache)</option>
                <option value="fast">fast (opt-in sccache/ccache sync)</option>
              </select>
            </label>
          </>
        ) : (
          <label className="block text-xs font-medium text-gray-700">
            Source Package Archive (SRPM, recipe tarball, etc.)
            <input
              type="file"
              onChange={(e) => setFile(e.target.files?.[0] ?? null)}
              className="mt-1 w-full border border-gray-200 rounded-md px-3 py-2 text-sm"
            />
          </label>
        )}

        <label className="flex items-start gap-2 text-xs text-gray-700">
          <input
            type="checkbox"
            checked={isScratch}
            onChange={(e) => setIsScratch(e.target.checked)}
            className="mt-0.5"
          />
          <span>
            Scratch build (unsigned trial build: does not reserve formal NVR or publish to release
            repositories)
          </span>
        </label>

        <button
          type="submit"
          disabled={submitting || targets.length === 0}
          className="w-full sm:w-auto px-4 py-2 rounded-md bg-blue-600 text-white text-sm font-medium hover:bg-blue-700 disabled:opacity-60"
        >
          {submitting ? "Submitting..." : "Submit Build"}
        </button>
      </form>
    </div>
  );
}
