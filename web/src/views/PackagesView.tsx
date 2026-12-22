import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ArrowLeft, Copy, ExternalLink, Pencil, Plus, Search } from "lucide-react";
import {
  api,
  buildTagRepoPath,
  formatBytes,
  formatPackageVersion,
  formatTimestamp,
  toAbsoluteUrl,
} from "../api";
import { BuildsTable } from "../components/BuildsTable";
import { SourceBadge } from "../components/InstalledPackagesPanel";
import { Modal } from "../components/Modal";
import { PageTabs } from "../components/PageTabs";
import { StatusBadge } from "../components/StatusBadge";
import { isTypingTarget, useEscape, useSlashFocus } from "../hooks/useKeyboardShortcuts";
import type { PackagesTab } from "../routing";
import type {
  BuildRecord,
  DistroProfileDto,
  ImpactedBuildsResponse,
  PackageDetailResponse,
  PackageSummary,
  TagRecord,
  WorkerRecord,
} from "../types";

export interface ImpactLookupSeed {
  pkgName: string;
  version?: string;
  release?: string;
  arch?: string;
  distro?: string;
  nonce: number;
}

function safeExternalUrl(url: string): string | null {
  try {
    const parsed = new URL(url);
    return parsed.protocol === "https:" || parsed.protocol === "http:" ? parsed.toString() : null;
  } catch {
    return null;
  }
}

export function PackagesView({
  packages,
  tags,
  profiles,
  workers,
  builds,
  activeTab,
  selectedPackage,
  impactSeed,
  onChangeTab,
  onSelectPackage,
  onSelectTag,
  onSelectTarget,
  onSelectBuild,
  onUpdateImpactQuery,
  onSubmitForPackage,
  onRefresh,
  onNotify,
}: {
  packages: PackageSummary[];
  tags: TagRecord[];
  profiles: DistroProfileDto[];
  workers: WorkerRecord[];
  builds: BuildRecord[];
  activeTab: PackagesTab;
  selectedPackage: string | null;
  impactSeed: ImpactLookupSeed | null;
  onChangeTab: (tab: PackagesTab) => void;
  onSelectPackage: (name: string | null) => void;
  onSelectTag: (name: string) => void;
  onSelectTarget: (name: string) => void;
  onSelectBuild: (b: BuildRecord) => void;
  onUpdateImpactQuery: (
    q: { pkg: string; version: string; release: string; arch: string; distro: string } | null
  ) => void;
  onSubmitForPackage: (packageName: string) => void;
  onRefresh: () => void;
  onNotify: (m: string) => void;
}) {
  // List filters
  const [search, setSearch] = useState("");
  const [distroFilter, setDistroFilter] = useState("");
  const [tagFilter, setTagFilter] = useState("");
  const [ownerFilter, setOwnerFilter] = useState("");
  const searchInputRef = useRef<HTMLInputElement | null>(null);
  const impactPkgInputRef = useRef<HTMLInputElement | null>(null);

  // Register / edit modal state
  const [modalMode, setModalMode] = useState<"create" | "edit" | null>(null);
  const [formName, setFormName] = useState("");
  const [formRepoUrl, setFormRepoUrl] = useState("");
  const [formDefaultRef, setFormDefaultRef] = useState("main");
  const [formDescription, setFormDescription] = useState("");
  const [formOwner, setFormOwner] = useState("admin");
  const [saving, setSaving] = useState(false);

  // Package detail state
  const [detail, setDetail] = useState<PackageDetailResponse | null>(null);
  const [detailLoading, setDetailLoading] = useState(false);
  const [detailError, setDetailError] = useState<string | null>(null);
  const [detailBindTag, setDetailBindTag] = useState("");
  const [detailDistroFilter, setDetailDistroFilter] = useState("");
  const [detailTargetFilter, setDetailTargetFilter] = useState("");
  const [detailStateFilter, setDetailStateFilter] = useState("");
  const [includeScratch, setIncludeScratch] = useState(true);

  // Dependency impact reverse-lookup state
  const [impactPkg, setImpactPkg] = useState("");
  const [impactVersion, setImpactVersion] = useState("");
  const [impactRelease, setImpactRelease] = useState("");
  const [impactArch, setImpactArch] = useState("");
  const [impactDistro, setImpactDistro] = useState("");
  const [impactLoading, setImpactLoading] = useState(false);
  const [impactResult, setImpactResult] = useState<ImpactedBuildsResponse | null>(null);
  const lastSeedNonceRef = useRef<number | null>(null);

  useSlashFocus(
    activeTab === "impact" && !selectedPackage ? impactPkgInputRef : searchInputRef,
    !modalMode && !selectedPackage
  );

  // Escape leaves package detail back to list (when no modal/drawer sits above)
  useEscape(
    () => {
      if (selectedPackage) onSelectPackage(null);
    },
    Boolean(selectedPackage && !modalMode),
    { ignoreWhenDialogOpen: true }
  );

  const openCreateModal = useCallback(() => {
    setFormName("");
    setFormRepoUrl("");
    setFormDefaultRef("main");
    setFormDescription("");
    setFormOwner("admin");
    setModalMode("create");
  }, []);

  const openEditModal = useCallback((pkg: PackageSummary | PackageDetailResponse["package"]) => {
    setFormName(pkg.name);
    setFormRepoUrl(pkg.upstream_repo_url);
    setFormDefaultRef(pkg.default_ref || "main");
    setFormDescription(pkg.description);
    setFormOwner(pkg.owner || "admin");
    setModalMode("edit");
  }, []);

  // `n` shortcut creates a new package when not typing or viewing a modal
  useEffect(() => {
    if (selectedPackage || modalMode) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "n" || e.metaKey || e.ctrlKey || e.altKey) return;
      if (isTypingTarget(e.target)) return;
      if (document.querySelector('[role="dialog"]')) return;
      e.preventDefault();
      openCreateModal();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [selectedPackage, modalMode, openCreateModal]);

  const loadPackageDetail = useCallback(async (name: string) => {
    setDetailLoading(true);
    setDetailError(null);
    try {
      const data = await api.packageDetail(name);
      setDetail(data);
    } catch (err) {
      setDetail(null);
      setDetailError((err as Error).message);
    } finally {
      setDetailLoading(false);
    }
  }, []);

  useEffect(() => {
    if (!selectedPackage) {
      setDetail(null);
      setDetailError(null);
      return;
    }
    setDetailDistroFilter("");
    setDetailTargetFilter("");
    setDetailStateFilter("");
    setIncludeScratch(true);
    loadPackageDetail(selectedPackage);
  }, [selectedPackage, loadPackageDetail]);

  // Keep detail builds/tags fresh when parent polls (only if same package is still selected)
  useEffect(() => {
    if (!selectedPackage) return;
    api
      .packageDetail(selectedPackage)
      .then((data) => {
        setDetail(data);
        setDetailError(null);
      })
      .catch(() => {});
  }, [selectedPackage, builds.length]);

  useEffect(() => {
    if (tags.length > 0 && !tags.some((t) => t.name === detailBindTag)) {
      setDetailBindTag(tags[0].name);
    }
  }, [tags, detailBindTag]);

  const availableArches = useMemo(() => {
    const set = new Set<string>();
    for (const p of profiles) {
      for (const a of p.arches) set.add(a);
    }
    for (const w of workers) set.add(w.arch);
    return Array.from(set).sort();
  }, [profiles, workers]);

  const availableOwners = useMemo(() => {
    const set = new Set<string>();
    for (const p of packages) {
      if (p.owner) set.add(p.owner);
    }
    return Array.from(set).sort();
  }, [packages]);

  const availableDistros = useMemo(() => {
    const set = new Set<string>();
    for (const p of profiles) set.add(p.id);
    for (const pkg of packages) {
      for (const d of pkg.distros) set.add(d);
    }
    return Array.from(set).sort();
  }, [profiles, packages]);

  const availableTagNames = useMemo(() => {
    const set = new Set<string>();
    for (const t of tags) set.add(t.name);
    for (const pkg of packages) {
      for (const t of pkg.allowed_tags) set.add(t);
    }
    return Array.from(set).sort();
  }, [tags, packages]);

  const latestBuildByPkg = useMemo(() => {
    const map = new Map<string, BuildRecord>();
    for (const b of builds) {
      const prev = map.get(b.package_name);
      if (!prev || new Date(b.created_at).getTime() > new Date(prev.created_at).getTime()) {
        map.set(b.package_name, b);
      }
    }
    return map;
  }, [builds]);

  const filteredPackages = useMemo(() => {
    const q = search.trim().toLowerCase();
    return packages.filter((p) => {
      if (distroFilter && !p.distros.includes(distroFilter)) return false;
      if (tagFilter && !p.allowed_tags.includes(tagFilter)) return false;
      if (ownerFilter && p.owner !== ownerFilter) return false;
      if (q) {
        const hay = [
          p.name,
          p.description,
          p.upstream_repo_url,
          p.owner,
          p.allowed_tags.join(" "),
          p.distros.join(" "),
        ]
          .join(" ")
          .toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
  }, [packages, search, distroFilter, tagFilter, ownerFilter]);

  const runImpactLookup = useCallback(
    async (
      params: {
        pkg: string;
        version?: string;
        release?: string;
        arch?: string;
        distro?: string;
      },
      syncUrl = true
    ) => {
      const trimmed = params.pkg.trim();
      if (!trimmed) {
        onNotify("Enter a dependency package name to search");
        return;
      }
      setImpactLoading(true);
      if (syncUrl) {
        onUpdateImpactQuery({
          pkg: trimmed,
          version: params.version?.trim() ?? "",
          release: params.release?.trim() ?? "",
          arch: params.arch?.trim() ?? "",
          distro: params.distro?.trim() ?? "",
        });
      }
      try {
        const res = await api.impactedBuilds(trimmed, {
          version: params.version,
          release: params.release,
          arch: params.arch,
          distro: params.distro,
        });
        setImpactResult(res);
      } catch (err) {
        onNotify((err as Error).message);
      } finally {
        setImpactLoading(false);
      }
    },
    [onNotify, onUpdateImpactQuery]
  );

  useEffect(() => {
    if (!impactSeed || !impactSeed.pkgName) return;
    if (lastSeedNonceRef.current === impactSeed.nonce) return;
    lastSeedNonceRef.current = impactSeed.nonce;
    setImpactPkg(impactSeed.pkgName);
    setImpactVersion(impactSeed.version ?? "");
    setImpactRelease(impactSeed.release ?? "");
    setImpactArch(impactSeed.arch ?? "");
    setImpactDistro(impactSeed.distro ?? "");
    runImpactLookup(
      {
        pkg: impactSeed.pkgName,
        version: impactSeed.version,
        release: impactSeed.release,
        arch: impactSeed.arch,
        distro: impactSeed.distro,
      },
      false
    );
  }, [impactSeed, runImpactLookup]);

  const handleOpenImpactedBuild = async (buildId: string) => {
    const existing = builds.find((b) => b.id === buildId);
    if (existing) {
      onSelectBuild(existing);
      return;
    }
    try {
      const fetched = await api.build(buildId);
      onSelectBuild(fetched);
    } catch (err) {
      onNotify((err as Error).message);
    }
  };

  const handleSavePackage = async (e: React.FormEvent) => {
    e.preventDefault();
    setSaving(true);
    try {
      await api.createPackage({
        name: formName.trim(),
        description: formDescription.trim(),
        upstream_repo_url: formRepoUrl.trim(),
        default_ref: formDefaultRef.trim() || "main",
        owner: formOwner.trim() || "admin",
      });
      onNotify(modalMode === "edit" ? `Updated ${formName.trim()}` : `Registered ${formName.trim()}`);
      setModalMode(null);
      onRefresh();
      if (selectedPackage === formName.trim()) {
        await loadPackageDetail(formName.trim());
      }
    } catch (err) {
      onNotify((err as Error).message);
    } finally {
      setSaving(false);
    }
  };

  const handleToggleTagBlock = async (tagName: string, pkgName: string, owner: string, blocked: boolean) => {
    try {
      await api.addTagPackage(tagName, {
        package_name: pkgName,
        owner: owner || "admin",
        blocked,
      });
      onNotify(blocked ? `Blocked ${pkgName} in ${tagName}` : `Allowed ${pkgName} in ${tagName}`);
      onRefresh();
      if (selectedPackage === pkgName) {
        await loadPackageDetail(pkgName);
      }
    } catch (err) {
      onNotify((err as Error).message);
    }
  };

  const copyText = async (text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      onNotify("Copied to clipboard");
    } catch {
      onNotify("Clipboard unavailable");
    }
  };

  const packageFormModal = modalMode && (
    <Modal
      title={modalMode === "edit" ? `Edit Package: ${formName}` : "Register Package"}
      subtitle={
        modalMode === "edit"
          ? "Updates metadata and default upstream source for this package."
          : "Register a package repository for builds, tag allowlists, and mass rebuilds."
      }
      onClose={() => setModalMode(null)}
    >
      <form onSubmit={handleSavePackage} className="space-y-3.5">
        <div className="grid grid-cols-1 sm:grid-cols-2 gap-3">
          <label className="block text-xs font-medium text-gray-700">
            Package Name *
            <input
              value={formName}
              onChange={(e) => setFormName(e.target.value)}
              placeholder="e.g. my-package"
              disabled={modalMode === "edit"}
              className="mt-1 w-full border border-gray-200 rounded-md px-3 py-2 text-xs font-mono bg-white disabled:bg-gray-50 disabled:text-gray-500"
              required
            />
          </label>
          <label className="block text-xs font-medium text-gray-700">
            Owner
            <input
              value={formOwner}
              onChange={(e) => setFormOwner(e.target.value)}
              placeholder="admin"
              className="mt-1 w-full border border-gray-200 rounded-md px-3 py-2 text-xs font-mono bg-white"
            />
          </label>
        </div>

        <label className="block text-xs font-medium text-gray-700">
          Upstream Repository URL *
          <input
            value={formRepoUrl}
            onChange={(e) => setFormRepoUrl(e.target.value)}
            placeholder="https://git.example.com/org/repo"
            className="mt-1 w-full border border-gray-200 rounded-md px-3 py-2 text-xs font-mono bg-white"
            required
          />
        </label>

        <div className="grid grid-cols-1 sm:grid-cols-3 gap-3">
          <label className="block text-xs font-medium text-gray-700">
            Default Ref
            <input
              value={formDefaultRef}
              onChange={(e) => setFormDefaultRef(e.target.value)}
              placeholder="main"
              className="mt-1 w-full border border-gray-200 rounded-md px-3 py-2 text-xs font-mono bg-white"
            />
          </label>
          <label className="block text-xs font-medium text-gray-700 sm:col-span-2">
            Description
            <input
              value={formDescription}
              onChange={(e) => setFormDescription(e.target.value)}
              placeholder="Short description"
              className="mt-1 w-full border border-gray-200 rounded-md px-3 py-2 text-xs bg-white"
            />
          </label>
        </div>

        <div className="flex flex-col-reverse sm:flex-row sm:justify-end gap-2 pt-2 border-t border-gray-100">
          <button
            type="button"
            onClick={() => setModalMode(null)}
            className="min-h-[38px] px-3.5 py-1.5 rounded-md border border-gray-200 text-xs font-medium text-gray-700 hover:bg-gray-50"
          >
            Cancel
          </button>
          <button
            type="submit"
            disabled={saving}
            className="min-h-[38px] px-4 py-1.5 rounded-md bg-blue-600 text-white text-xs font-medium hover:bg-blue-700 disabled:opacity-60"
          >
            {saving ? "Saving..." : modalMode === "edit" ? "Save Changes" : "Register Package"}
          </button>
        </div>
      </form>
    </Modal>
  );

  // ---- Package Detail View (Koji packageinfo style) ----
  if (selectedPackage) {
    const pkgSummary = packages.find((p) => p.name === selectedPackage) ?? null;
    const pkg = detail?.package ?? pkgSummary;
    const tagBindings = detail?.tag_bindings ?? [];
    const allPkgBuilds = detail?.builds ?? builds.filter((b) => b.package_name === selectedPackage);

    const detailDistros = Array.from(new Set(allPkgBuilds.map((b) => b.distro_profile_id))).sort();
    const detailTargets = Array.from(new Set(allPkgBuilds.map((b) => b.target_name))).sort();
    const detailStates = Array.from(new Set(allPkgBuilds.map((b) => b.state))).sort();

    const filteredPkgBuilds = allPkgBuilds.filter((b) => {
      if (!includeScratch && b.is_scratch) return false;
      if (detailDistroFilter && b.distro_profile_id !== detailDistroFilter) return false;
      if (detailTargetFilter && b.target_name !== detailTargetFilter) return false;
      if (detailStateFilter && b.state !== detailStateFilter) return false;
      return true;
    });

    const succeededCount = allPkgBuilds.filter((b) => b.state === "succeeded").length;
    const latestArtifactBuild =
      allPkgBuilds.find((b) => b.state === "succeeded" && b.artifacts.length > 0) ?? null;
    const repoHref = pkg?.upstream_repo_url ? safeExternalUrl(pkg.upstream_repo_url) : null;
    const sourcePrepEntries = pkg?.source_prep ? Object.entries(pkg.source_prep) : [];

    return (
      <div className="space-y-5">
        {/* Breadcrumb + actions */}
        <div className="flex flex-col sm:flex-row sm:items-center sm:justify-between gap-3 pb-3 border-b border-gray-200">
          <div className="min-w-0 space-y-1">
            <button
              type="button"
              onClick={() => onSelectPackage(null)}
              className="inline-flex items-center gap-1.5 text-xs font-medium text-gray-500 hover:text-gray-900"
            >
              <ArrowLeft className="w-3.5 h-3.5" />
              <span>Packages</span>
              <kbd className="kbd-hint hidden sm:inline-flex ml-1">Esc</kbd>
            </button>
            <div className="flex flex-wrap items-center gap-2">
              <h2 className="font-mono text-lg font-semibold text-gray-900 break-all">
                {selectedPackage}
              </h2>
              {pkg && (
                <span className="font-mono text-[11px] px-2 py-0.5 rounded bg-gray-100 text-gray-600">
                  {succeededCount}/{allPkgBuilds.length} succeeded
                </span>
              )}
            </div>
            {pkg?.description && <p className="text-xs text-gray-500">{pkg.description}</p>}
          </div>

          <div className="flex flex-wrap items-center gap-2 shrink-0">
            <button
              type="button"
              onClick={() => {
                onSelectPackage(null);
                onChangeTab("impact");
                setImpactPkg(selectedPackage);
                setImpactVersion("");
                setImpactRelease("");
                setImpactArch("");
                setImpactDistro("");
                runImpactLookup({ pkg: selectedPackage });
              }}
              className="min-h-[38px] inline-flex items-center gap-1.5 px-3 py-1.5 rounded-md border border-gray-200 bg-white text-xs font-medium text-gray-700 hover:bg-gray-50"
            >
              <Search className="w-3.5 h-3.5" />
              Impact Lookup
            </button>
            {pkg && (
              <button
                type="button"
                onClick={() => openEditModal(pkg)}
                className="min-h-[38px] inline-flex items-center gap-1.5 px-3 py-1.5 rounded-md border border-gray-200 bg-white text-xs font-medium text-gray-700 hover:bg-gray-50"
              >
                <Pencil className="w-3.5 h-3.5" />
                Edit
              </button>
            )}
            <button
              type="button"
              onClick={() => onSubmitForPackage(selectedPackage)}
              className="min-h-[38px] inline-flex items-center gap-1.5 px-3.5 py-1.5 rounded-md bg-blue-600 text-white text-xs font-medium hover:bg-blue-700"
            >
              <Plus className="w-3.5 h-3.5" />
              Submit Build
            </button>
          </div>
        </div>

        {detailError && !pkg && (
          <div className="p-4 border border-rose-200 bg-rose-50 rounded-lg text-xs text-rose-700">
            Could not load package details for <span className="font-mono">{selectedPackage}</span>:{" "}
            {detailError}
          </div>
        )}

        {/* Summary & Source */}
        {pkg && (
          <section className="border border-gray-200 rounded-lg bg-white overflow-hidden">
            <div className="px-4 sm:px-5 py-3 border-b border-gray-200 text-xs font-semibold text-gray-900">
              Package Summary
            </div>
            <dl className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 divide-y sm:divide-y-0 sm:gap-px bg-gray-100 text-xs">
              <div className="bg-white p-4 space-y-1">
                <dt className="text-gray-500">Owner</dt>
                <dd className="font-mono text-gray-900">{pkg.owner || "—"}</dd>
              </div>
              <div className="bg-white p-4 space-y-1">
                <dt className="text-gray-500">Default Ref</dt>
                <dd className="font-mono text-gray-900">{pkg.default_ref || "main"}</dd>
              </div>
              <div className="bg-white p-4 space-y-1 sm:col-span-2">
                <dt className="text-gray-500">Upstream Repository</dt>
                <dd className="font-mono text-gray-900 break-all">
                  {repoHref ? (
                    <a
                      href={repoHref}
                      target="_blank"
                      rel="noreferrer"
                      className="inline-flex items-center gap-1 text-blue-600 hover:text-blue-700 hover:underline"
                    >
                      <span>{pkg.upstream_repo_url}</span>
                      <ExternalLink className="w-3 h-3 shrink-0" />
                    </a>
                  ) : (
                    pkg.upstream_repo_url || "—"
                  )}
                </dd>
              </div>
            </dl>
            <div className="px-4 sm:px-5 py-2.5 border-t border-gray-100 text-[11px] font-mono text-gray-500 flex flex-wrap gap-x-4 gap-y-1">
              <span>registered: {formatTimestamp(pkg.created_at)}</span>
              {detailLoading && <span>refreshing...</span>}
            </div>
            {sourcePrepEntries.length > 0 && (
              <div className="px-4 sm:px-5 py-3 border-t border-gray-200 bg-gray-50 space-y-2">
                <div className="text-[11px] font-semibold uppercase tracking-wide text-gray-500">
                  Source Prep Overrides
                </div>
                <pre className="text-[11px] font-mono text-gray-700 overflow-x-auto leading-relaxed">
                  {JSON.stringify(pkg.source_prep, null, 2)}
                </pre>
              </div>
            )}
          </section>
        )}

        {/* Latest Package Artifacts & Download Links */}
        {latestArtifactBuild && (
          <section className="border border-gray-200 rounded-lg bg-white overflow-hidden">
            <div className="px-4 sm:px-5 py-3 border-b border-gray-200 flex flex-col sm:flex-row sm:items-center justify-between gap-2">
              <div className="flex flex-wrap items-center gap-2 text-xs">
                <h3 className="font-semibold text-gray-900">
                  Latest Package Downloads ({latestArtifactBuild.artifacts.length})
                </h3>
                <button
                  type="button"
                  onClick={() => onSelectBuild(latestArtifactBuild)}
                  className="font-mono text-[11px] text-blue-600 hover:text-blue-700 hover:underline"
                >
                  {latestArtifactBuild.nvr}
                </button>
                <span className="font-mono text-[11px] text-gray-400">
                  {latestArtifactBuild.distro_profile_id}
                </span>
              </div>
              {latestArtifactBuild.tags.length > 0 && (
                <div className="flex flex-wrap items-center gap-1.5">
                  {latestArtifactBuild.tags.map((tg) => (
                    <a
                      key={tg}
                      href={buildTagRepoPath(latestArtifactBuild.distro_profile_id, tg)}
                      target="_blank"
                      rel="noreferrer"
                      className="inline-flex items-center gap-1 font-mono text-[11px] px-2 py-0.5 rounded bg-gray-50 border border-gray-200 text-blue-600 hover:border-blue-300"
                    >
                      <span>repo/{tg}</span>
                      <ExternalLink className="w-3 h-3 shrink-0" />
                    </a>
                  ))}
                </div>
              )}
            </div>
            <div className="divide-y divide-gray-200">
              {latestArtifactBuild.artifacts.map((a) => {
                const fullUrl = toAbsoluteUrl(a.download_url);
                return (
                  <div
                    key={a.filename}
                    className="px-4 sm:px-5 py-3 flex flex-col sm:flex-row sm:items-center justify-between gap-2.5 text-xs"
                  >
                    <div className="min-w-0 space-y-1">
                      <div className="font-mono font-medium text-gray-900 break-all">
                        {a.filename}
                        {a.kind && (
                          <span className="ml-2 font-sans text-[10px] px-1.5 py-0.5 rounded bg-gray-100 text-gray-600">
                            {a.kind}
                          </span>
                        )}
                        {a.signed && (
                          <span className="ml-2 font-sans text-[10px] px-1.5 py-0.5 rounded bg-emerald-50 text-emerald-700 border border-emerald-200">
                            signed
                          </span>
                        )}
                      </div>
                      <div className="font-mono text-[11px] text-gray-500">
                        {a.arch} · {formatBytes(a.size_bytes)} · sha256:{a.sha256.slice(0, 16)}
                      </div>
                      <div className="font-mono text-[11px] break-all">
                        <a
                          href={a.download_url}
                          className="text-blue-600 hover:text-blue-700 hover:underline"
                        >
                          {fullUrl}
                        </a>
                      </div>
                    </div>
                    <div className="flex items-center gap-2 shrink-0">
                      <button
                        type="button"
                        onClick={() => copyText(fullUrl)}
                        className="inline-flex items-center gap-1 px-2.5 py-1 rounded border border-gray-200 bg-white text-gray-700 hover:bg-gray-50 font-medium"
                      >
                        <Copy className="w-3 h-3" />
                        Copy URL
                      </button>
                      <a
                        href={a.download_url}
                        download={a.filename}
                        className="px-2.5 py-1 rounded bg-blue-600 text-white hover:bg-blue-700 font-medium"
                      >
                        Download
                      </a>
                    </div>
                  </div>
                );
              })}
            </div>
          </section>
        )}

        {/* Tags Allowlist / Blocklist */}
        <section className="border border-gray-200 rounded-lg bg-white overflow-hidden">
          <div className="px-4 sm:px-5 py-3 border-b border-gray-200 flex flex-col sm:flex-row sm:items-center sm:justify-between gap-2.5">
            <h3 className="text-xs font-semibold text-gray-900">
              Tag Bindings ({tagBindings.length})
            </h3>
            {tags.length > 0 && (
              <div className="flex flex-wrap items-center gap-2">
                <select
                  aria-label="Select tag to allow package"
                  value={detailBindTag}
                  onChange={(e) => setDetailBindTag(e.target.value)}
                  className="min-h-[34px] border border-gray-200 rounded-md px-2.5 py-1 text-xs font-mono bg-white flex-1 sm:flex-initial"
                >
                  {tags.map((t) => (
                    <option key={t.id} value={t.name}>
                      {t.name}
                    </option>
                  ))}
                </select>
                <button
                  type="button"
                  onClick={() =>
                    handleToggleTagBlock(detailBindTag, selectedPackage, pkg?.owner || "admin", false)
                  }
                  disabled={!detailBindTag}
                  className="min-h-[34px] px-3 py-1 rounded-md border border-gray-200 bg-white text-xs font-medium text-gray-700 hover:bg-gray-50 disabled:opacity-60"
                >
                  Allow in Tag
                </button>
              </div>
            )}
          </div>
          {tagBindings.length === 0 ? (
            <div className="p-4 text-xs text-gray-500">
              Not explicitly bound to any tag yet. Select a tag above to allow builds.
            </div>
          ) : (
            <div className="divide-y divide-gray-200">
              {tagBindings.map((tb) => {
                const matchedTag = tags.find((t) => t.name === tb.tag_name);
                return (
                  <div
                    key={`${tb.tag_name}-${tb.package_name}`}
                    className="px-4 sm:px-5 py-3 flex flex-col sm:flex-row sm:items-center justify-between gap-2 text-xs"
                  >
                    <div className="flex flex-wrap items-center gap-2 min-w-0">
                      <button
                        type="button"
                        onClick={() => onSelectTag(tb.tag_name)}
                        className="font-mono font-semibold text-blue-600 hover:text-blue-700 hover:underline break-all text-left"
                      >
                        {tb.tag_name}
                      </button>
                      <span
                        className={`font-mono text-[10px] px-1.5 py-0.5 rounded border ${
                          tb.blocked
                            ? "bg-rose-50 text-rose-700 border-rose-200"
                            : "bg-emerald-50 text-emerald-700 border-emerald-200"
                        }`}
                      >
                        {tb.blocked ? "blocked" : "allowed"}
                      </span>
                      <span className="font-mono text-[11px] text-gray-500">owner: {tb.owner}</span>
                      {matchedTag && (
                        <a
                          href={buildTagRepoPath(matchedTag.distro_profile_id, tb.tag_name)}
                          target="_blank"
                          rel="noreferrer"
                          className="inline-flex items-center gap-1 font-mono text-[11px] text-blue-600 hover:text-blue-700 hover:underline"
                        >
                          <span>Repo</span>
                          <ExternalLink className="w-3 h-3 shrink-0" />
                        </a>
                      )}
                    </div>
                    <div className="flex items-center gap-3 shrink-0">
                      <span className="font-mono text-[11px] text-gray-400">
                        {formatTimestamp(tb.added_at)}
                      </span>
                      <button
                        type="button"
                        onClick={() =>
                          handleToggleTagBlock(tb.tag_name, tb.package_name, tb.owner, !tb.blocked)
                        }
                        className="min-h-[32px] px-2.5 py-1 rounded border border-gray-200 text-xs font-medium text-gray-700 hover:bg-gray-50"
                      >
                        {tb.blocked ? "Unblock" : "Block"}
                      </button>
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </section>

        {/* Builds History */}
        <section className="space-y-3">
          <div className="flex flex-col sm:flex-row sm:items-center justify-between gap-2">
            <h3 className="text-sm font-semibold text-gray-900">
              Builds ({filteredPkgBuilds.length}
              {filteredPkgBuilds.length !== allPkgBuilds.length ? ` of ${allPkgBuilds.length}` : ""})
            </h3>
            <div className="flex flex-wrap items-center gap-2">
              {detailDistros.length > 1 && (
                <select
                  aria-label="Filter builds by distro"
                  value={detailDistroFilter}
                  onChange={(e) => setDetailDistroFilter(e.target.value)}
                  className="min-h-[34px] border border-gray-200 rounded-md px-2.5 py-1 text-xs font-mono bg-white"
                >
                  <option value="">All distros</option>
                  {detailDistros.map((d) => (
                    <option key={d} value={d}>
                      {d}
                    </option>
                  ))}
                </select>
              )}
              {detailTargets.length > 1 && (
                <select
                  aria-label="Filter builds by target"
                  value={detailTargetFilter}
                  onChange={(e) => setDetailTargetFilter(e.target.value)}
                  className="min-h-[34px] border border-gray-200 rounded-md px-2.5 py-1 text-xs font-mono bg-white"
                >
                  <option value="">All targets</option>
                  {detailTargets.map((t) => (
                    <option key={t} value={t}>
                      {t}
                    </option>
                  ))}
                </select>
              )}
              {detailStates.length > 1 && (
                <select
                  aria-label="Filter builds by state"
                  value={detailStateFilter}
                  onChange={(e) => setDetailStateFilter(e.target.value)}
                  className="min-h-[34px] border border-gray-200 rounded-md px-2.5 py-1 text-xs font-mono bg-white"
                >
                  <option value="">All states</option>
                  {detailStates.map((st) => (
                    <option key={st} value={st}>
                      {st}
                    </option>
                  ))}
                </select>
              )}
              <label className="inline-flex items-center gap-1.5 text-xs text-gray-600 px-2 py-1">
                <input
                  type="checkbox"
                  checked={includeScratch}
                  onChange={(e) => setIncludeScratch(e.target.checked)}
                />
                Include scratch
              </label>
            </div>
          </div>

          <BuildsTable
            builds={filteredPkgBuilds}
            tags={tags}
            showPackage={false}
            showTarget={true}
            emptyMessage="No builds recorded for this package yet."
            onSelectBuild={onSelectBuild}
            onSelectTarget={onSelectTarget}
            onSelectTag={onSelectTag}
            onRefresh={() => {
              onRefresh();
              loadPackageDetail(selectedPackage);
            }}
            onNotify={onNotify}
          />
        </section>

        {packageFormModal}
      </div>
    );
  }

  // ---- Main Packages View (Tabs: Packages | Impact Lookup) ----
  return (
    <div className="space-y-5">
      <PageTabs
        ariaLabel="Packages sections"
        active={activeTab}
        onChange={onChangeTab}
        tabs={[
          { key: "list", label: "Packages", count: packages.length },
          { key: "impact", label: "Impact Lookup" },
        ]}
        actions={
          <button
            type="button"
            onClick={openCreateModal}
            className="w-full sm:w-auto min-h-[38px] inline-flex items-center justify-center gap-1.5 px-3.5 py-1.5 rounded-md bg-blue-600 text-white text-xs font-medium hover:bg-blue-700"
          >
            <Plus className="w-3.5 h-3.5" />
            <span>Register Package</span>
            <kbd className="hidden md:inline-flex items-center justify-center px-1 h-4 rounded text-[10px] font-mono bg-blue-500/50 text-white border border-blue-400/50">
              n
            </kbd>
          </button>
        }
      />

      {activeTab === "list" && (
        <div role="tabpanel" aria-label="Packages list" className="space-y-4">
          {/* Filter bar */}
          <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-5 gap-2.5">
            <div className="relative sm:col-span-2">
              <Search className="w-3.5 h-3.5 text-gray-400 absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
              <input
                ref={searchInputRef}
                value={search}
                onChange={(e) => setSearch(e.target.value)}
                placeholder="Search package, repo URL, or owner..."
                className="w-full min-h-[38px] pl-8 pr-9 py-1.5 text-xs border border-gray-200 rounded-md bg-white"
              />
              <kbd className="kbd-hint hidden md:inline-flex absolute right-2 top-1/2 -translate-y-1/2 pointer-events-none">
                /
              </kbd>
            </div>
            <select
              aria-label="Filter packages by distro"
              value={distroFilter}
              onChange={(e) => setDistroFilter(e.target.value)}
              className="min-h-[38px] border border-gray-200 rounded-md px-2.5 py-1.5 text-xs bg-white font-mono"
            >
              <option value="">All distros</option>
              {availableDistros.map((d) => (
                <option key={d} value={d}>
                  {d}
                </option>
              ))}
            </select>
            <select
              aria-label="Filter packages by tag"
              value={tagFilter}
              onChange={(e) => setTagFilter(e.target.value)}
              className="min-h-[38px] border border-gray-200 rounded-md px-2.5 py-1.5 text-xs bg-white font-mono"
            >
              <option value="">All tags</option>
              {availableTagNames.map((t) => (
                <option key={t} value={t}>
                  {t}
                </option>
              ))}
            </select>
            <select
              aria-label="Filter packages by owner"
              value={ownerFilter}
              onChange={(e) => setOwnerFilter(e.target.value)}
              className="min-h-[38px] border border-gray-200 rounded-md px-2.5 py-1.5 text-xs bg-white font-mono"
            >
              <option value="">All owners</option>
              {availableOwners.map((o) => (
                <option key={o} value={o}>
                  {o}
                </option>
              ))}
            </select>
          </div>

          <section className="border border-gray-200 rounded-lg overflow-hidden bg-white">
            {filteredPackages.length === 0 ? (
              <div className="p-6 text-center space-y-2">
                <div className="text-xs text-gray-500">
                  {packages.length === 0
                    ? "No packages registered yet."
                    : "No packages match the current filters."}
                </div>
                {packages.length === 0 ? (
                  <button
                    type="button"
                    onClick={openCreateModal}
                    className="inline-flex items-center gap-1.5 px-3 py-1.5 rounded-md bg-blue-600 text-white text-xs font-medium hover:bg-blue-700"
                  >
                    <Plus className="w-3.5 h-3.5" />
                    Register your first package
                  </button>
                ) : (
                  <button
                    type="button"
                    onClick={() => {
                      setSearch("");
                      setDistroFilter("");
                      setTagFilter("");
                      setOwnerFilter("");
                    }}
                    className="text-xs font-medium text-blue-600 hover:text-blue-700"
                  >
                    Clear filters
                  </button>
                )}
              </div>
            ) : (
              <>
                {/* Mobile cards */}
                <div className="md:hidden divide-y divide-gray-200">
                  {filteredPackages.map((p) => {
                    const latest = latestBuildByPkg.get(p.name);
                    const upstreamHref = p.upstream_repo_url
                      ? safeExternalUrl(p.upstream_repo_url)
                      : null;
                    return (
                      <div key={p.id} className="p-4 space-y-2.5 text-xs">
                        <div className="flex items-start justify-between gap-2">
                          <div className="min-w-0">
                            <button
                              type="button"
                              onClick={() => onSelectPackage(p.name)}
                              className="font-mono text-sm font-semibold text-blue-600 hover:text-blue-700 text-left break-all"
                            >
                              {p.name}
                            </button>
                            {p.description && (
                              <div className="text-gray-500 mt-0.5">{p.description}</div>
                            )}
                            {upstreamHref && (
                              <a
                                href={upstreamHref}
                                target="_blank"
                                rel="noreferrer"
                                className="mt-1 inline-flex items-center gap-1 font-mono text-[11px] text-gray-500 hover:text-blue-600 hover:underline break-all"
                              >
                                <span>{p.upstream_repo_url}</span>
                                <ExternalLink className="w-3 h-3 shrink-0" />
                              </a>
                            )}
                          </div>
                          <span className="font-mono text-gray-700 shrink-0">
                            {p.succeeded_count}/{p.build_count} ok
                          </span>
                        </div>

                        {latest && (
                          <div className="flex flex-wrap items-center gap-2 pt-0.5">
                            <span className="text-[11px] text-gray-400">latest:</span>
                            <button
                              type="button"
                              onClick={() => onSelectBuild(latest)}
                              className="font-mono text-[11px] text-gray-800 hover:text-blue-600 break-all text-left"
                            >
                              {latest.nvr}
                            </button>
                            <StatusBadge state={latest.state} />
                          </div>
                        )}

                        <div className="flex flex-wrap items-center gap-1.5 font-mono text-[11px] text-gray-500">
                          <span>owner: {p.owner || "—"}</span>
                          {p.distros.length > 0 && <span>· {p.distros.join(", ")}</span>}
                        </div>

                        {p.allowed_tags.length > 0 && (
                          <div className="flex flex-wrap gap-1">
                            {p.allowed_tags.map((tg) => (
                              <button
                                key={tg}
                                type="button"
                                onClick={() => onSelectTag(tg)}
                                className="font-mono text-[11px] px-1.5 py-0.5 rounded bg-gray-50 border border-gray-200 text-gray-700 hover:border-blue-300 hover:text-blue-700"
                              >
                                {tg}
                              </button>
                            ))}
                          </div>
                        )}
                      </div>
                    );
                  })}
                </div>

                {/* Desktop table */}
                <div className="hidden md:block overflow-x-auto">
                  <table className="w-full text-sm">
                    <thead className="bg-gray-50 text-gray-500 text-xs uppercase">
                      <tr>
                        <th className="text-left px-5 py-2.5 font-medium">Package</th>
                        <th className="text-left px-4 py-2.5 font-medium">Latest Build</th>
                        <th className="text-left px-4 py-2.5 font-medium">Distros</th>
                        <th className="text-left px-4 py-2.5 font-medium">Allowed Tags</th>
                        <th className="text-left px-4 py-2.5 font-medium">Owner</th>
                        <th className="text-right px-5 py-2.5 font-medium">Builds</th>
                      </tr>
                    </thead>
                    <tbody className="divide-y divide-gray-200">
                      {filteredPackages.map((p) => {
                        const latest = latestBuildByPkg.get(p.name);
                        const upstreamHref = p.upstream_repo_url
                          ? safeExternalUrl(p.upstream_repo_url)
                          : null;
                        return (
                          <tr key={p.id} className="hover:bg-gray-50">
                            <td className="px-5 py-3">
                              <button
                                type="button"
                                onClick={() => onSelectPackage(p.name)}
                                className="font-mono text-xs font-semibold text-blue-600 hover:text-blue-700 hover:underline text-left"
                              >
                                {p.name}
                              </button>
                              {p.description && (
                                <div className="text-[11px] text-gray-500 mt-0.5">
                                  {p.description}
                                </div>
                              )}
                              {upstreamHref && (
                                <div className="mt-0.5">
                                  <a
                                    href={upstreamHref}
                                    target="_blank"
                                    rel="noreferrer"
                                    className="inline-flex items-center gap-1 font-mono text-[11px] text-gray-500 hover:text-blue-600 hover:underline break-all"
                                  >
                                    <span>{p.upstream_repo_url}</span>
                                    <ExternalLink className="w-3 h-3 shrink-0" />
                                  </a>
                                </div>
                              )}
                            </td>
                            <td className="px-4 py-3">
                              {latest ? (
                                <div className="flex flex-wrap items-center gap-2">
                                  <button
                                    type="button"
                                    onClick={() => onSelectBuild(latest)}
                                    className="font-mono text-xs text-gray-800 hover:text-blue-600 hover:underline text-left"
                                  >
                                    {latest.nvr}
                                  </button>
                                  <StatusBadge state={latest.state} />
                                </div>
                              ) : (
                                <span className="text-xs text-gray-400">No builds</span>
                              )}
                            </td>
                            <td className="px-4 py-3 font-mono text-xs text-gray-600">
                              {p.distros.length ? p.distros.join(", ") : "—"}
                            </td>
                            <td className="px-4 py-3">
                              {p.allowed_tags.length ? (
                                <div className="flex flex-wrap gap-1">
                                  {p.allowed_tags.map((tg) => (
                                    <button
                                      key={tg}
                                      type="button"
                                      onClick={() => onSelectTag(tg)}
                                      className="font-mono text-[11px] px-1.5 py-0.5 rounded bg-gray-50 border border-gray-200 text-gray-700 hover:border-blue-300 hover:text-blue-700"
                                    >
                                      {tg}
                                    </button>
                                  ))}
                                </div>
                              ) : (
                                <span className="text-xs text-gray-400">—</span>
                              )}
                            </td>
                            <td className="px-4 py-3 font-mono text-xs text-gray-600">
                              {p.owner || "—"}
                            </td>
                            <td className="px-5 py-3 text-right font-mono text-xs text-gray-700 whitespace-nowrap">
                              <button
                                type="button"
                                onClick={() => onSelectPackage(p.name)}
                                className="hover:text-blue-600"
                              >
                                {p.succeeded_count}/{p.build_count} →
                              </button>
                            </td>
                          </tr>
                        );
                      })}
                    </tbody>
                  </table>
                </div>
              </>
            )}
          </section>
        </div>
      )}

      {activeTab === "impact" && (
        <section
          role="tabpanel"
          aria-label="Dependency impact lookup"
          className="border border-gray-200 rounded-lg bg-white overflow-hidden"
        >
          <div className="px-4 sm:px-5 py-3.5 border-b border-gray-200">
            <h2 className="text-sm font-semibold text-gray-900">
              Dependency Impact Reverse Lookup
            </h2>
            <p className="text-xs text-gray-500 mt-0.5">
              Find historical builds whose base or buildroot environment installed a specific
              dependency package (across any distro or package format).
            </p>
          </div>

          <form
            onSubmit={(e) => {
              e.preventDefault();
              runImpactLookup({
                pkg: impactPkg,
                version: impactVersion,
                release: impactRelease,
                arch: impactArch,
                distro: impactDistro,
              });
            }}
            className="p-4 sm:p-5 bg-gray-50/70 border-b border-gray-200 space-y-3"
          >
            <div className="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-6 gap-2.5">
              <div className="lg:col-span-2 relative">
                <label className="block text-[11px] font-medium text-gray-600 mb-1">
                  Dependency Package Name *
                </label>
                <div className="relative">
                  <input
                    ref={impactPkgInputRef}
                    value={impactPkg}
                    onChange={(e) => setImpactPkg(e.target.value)}
                    placeholder="e.g. glibc, openssl-libs, musl"
                    className="w-full min-h-[38px] border border-gray-200 rounded-md pl-3 pr-9 py-1.5 text-xs font-mono bg-white"
                    required
                  />
                  <kbd className="kbd-hint hidden md:inline-flex absolute right-2 top-1/2 -translate-y-1/2 pointer-events-none">
                    /
                  </kbd>
                </div>
              </div>
              <div>
                <label className="block text-[11px] font-medium text-gray-600 mb-1">
                  Version (optional)
                </label>
                <input
                  value={impactVersion}
                  onChange={(e) => setImpactVersion(e.target.value)}
                  placeholder="e.g. 2.43"
                  className="w-full min-h-[38px] border border-gray-200 rounded-md px-3 py-1.5 text-xs font-mono bg-white"
                />
              </div>
              <div>
                <label className="block text-[11px] font-medium text-gray-600 mb-1">
                  Release (optional)
                </label>
                <input
                  value={impactRelease}
                  onChange={(e) => setImpactRelease(e.target.value)}
                  placeholder="e.g. 10.fc44 or r0"
                  className="w-full min-h-[38px] border border-gray-200 rounded-md px-3 py-1.5 text-xs font-mono bg-white"
                />
              </div>
              <div>
                <label className="block text-[11px] font-medium text-gray-600 mb-1">
                  Arch (optional)
                </label>
                <input
                  list="impact-arch-options"
                  value={impactArch}
                  onChange={(e) => setImpactArch(e.target.value)}
                  placeholder="any arch"
                  className="w-full min-h-[38px] border border-gray-200 rounded-md px-3 py-1.5 text-xs font-mono bg-white"
                />
                <datalist id="impact-arch-options">
                  {availableArches.map((a) => (
                    <option key={a} value={a} />
                  ))}
                </datalist>
              </div>
              <div>
                <label className="block text-[11px] font-medium text-gray-600 mb-1">
                  Distro (optional)
                </label>
                <select
                  value={impactDistro}
                  onChange={(e) => setImpactDistro(e.target.value)}
                  className="w-full min-h-[38px] border border-gray-200 rounded-md px-2.5 py-1.5 text-xs font-mono bg-white"
                >
                  <option value="">Any distro</option>
                  {profiles.map((p) => (
                    <option key={p.id} value={p.id}>
                      {p.id}
                    </option>
                  ))}
                </select>
              </div>
            </div>

            <div className="flex flex-wrap items-center gap-2">
              <button
                type="submit"
                disabled={impactLoading}
                className="min-h-[38px] inline-flex items-center gap-1.5 px-3.5 py-1.5 rounded-md bg-blue-600 text-white text-xs font-medium hover:bg-blue-700 disabled:opacity-60"
              >
                <Search className="w-3.5 h-3.5" />
                {impactLoading ? "Searching..." : "Find Impacted Builds"}
              </button>
              {impactResult && (
                <button
                  type="button"
                  onClick={() => {
                    setImpactResult(null);
                    setImpactPkg("");
                    setImpactVersion("");
                    setImpactRelease("");
                    setImpactArch("");
                    setImpactDistro("");
                    onUpdateImpactQuery(null);
                  }}
                  className="min-h-[38px] px-3 py-1.5 text-xs text-gray-600 border border-gray-200 rounded-md bg-white hover:bg-gray-50"
                >
                  Clear
                </button>
              )}
            </div>
          </form>

          {impactResult && (
            <div className="p-4 sm:p-5 space-y-3">
              <div className="flex flex-wrap items-center justify-between gap-2 text-xs">
                <div className="text-gray-700">
                  Found <span className="font-mono font-semibold">{impactResult.count}</span>{" "}
                  impacted build{impactResult.count === 1 ? "" : "s"} for{" "}
                  <span className="font-mono font-semibold text-gray-900">
                    {impactResult.query.package}
                  </span>
                  {impactResult.query.version && (
                    <span className="font-mono text-gray-600">
                      ={impactResult.query.version}
                      {impactResult.query.release ? `-${impactResult.query.release}` : ""}
                    </span>
                  )}
                </div>
              </div>

              {impactResult.impacted_builds.length === 0 ? (
                <div className="text-xs text-gray-500 border border-gray-200 rounded-md p-4 bg-gray-50">
                  No historical builds matched this package query.
                </div>
              ) : (
                <div className="border border-gray-200 rounded-md divide-y divide-gray-200">
                  {impactResult.impacted_builds.map((item) => (
                    <div
                      key={item.build_id}
                      className="p-3.5 hover:bg-gray-50 flex flex-col sm:flex-row sm:items-start justify-between gap-3 text-xs"
                    >
                      <div className="space-y-1.5 min-w-0">
                        <div className="flex flex-wrap items-center gap-2">
                          <button
                            type="button"
                            onClick={() => handleOpenImpactedBuild(item.build_id)}
                            className="font-mono font-semibold text-blue-600 hover:text-blue-700 break-all text-left"
                          >
                            {item.nvr}
                          </button>
                          <StatusBadge state={item.state} />
                          {item.matched_layers.map((layer) => (
                            <span
                              key={layer}
                              className="font-mono text-[10px] px-1.5 py-0.5 rounded bg-gray-100 text-gray-700"
                            >
                              {layer}
                            </span>
                          ))}
                        </div>
                        <div className="font-mono text-[11px] text-gray-500 flex flex-wrap items-center gap-x-1.5 gap-y-0.5">
                          <button
                            type="button"
                            onClick={() => onSelectPackage(item.package_name)}
                            className="hover:text-blue-600 hover:underline"
                          >
                            {item.package_name}
                          </button>
                          <span>·</span>
                          <span>{item.distro_profile_id}</span>
                          <span>·</span>
                          <button
                            type="button"
                            onClick={() => onSelectTarget(item.target_name)}
                            className="hover:text-blue-600 hover:underline"
                          >
                            {item.target_name}
                          </button>
                          <span>·</span>
                          <span>{formatTimestamp(item.created_at)}</span>
                        </div>
                        <div className="flex flex-wrap gap-1.5 pt-0.5">
                          {item.matched_packages.map((mp, idx) => (
                            <span
                              key={`${mp.name}-${mp.version}-${idx}`}
                              className="inline-flex items-center gap-1.5 px-2 py-0.5 rounded bg-gray-50 border border-gray-200 font-mono text-[11px] text-gray-800"
                            >
                              <span>
                                {mp.name}-{formatPackageVersion(mp)}
                                {mp.arch ? `.${mp.arch}` : ""}
                              </span>
                              <SourceBadge source={mp.source} />
                            </span>
                          ))}
                        </div>
                      </div>
                      <button
                        type="button"
                        onClick={() => handleOpenImpactedBuild(item.build_id)}
                        className="shrink-0 self-start text-xs font-medium text-blue-600 hover:text-blue-700"
                      >
                        Inspect build →
                      </button>
                    </div>
                  ))}
                </div>
              )}
            </div>
          )}
        </section>
      )}

      {packageFormModal}
    </div>
  );
}
