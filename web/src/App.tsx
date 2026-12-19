import { useEffect, useState } from "react";
import {
  Activity,
  Box,
  Copy,
  GitBranch,
  KeyRound,
  Layers,
  Package,
  Pin,
  Plus,
  RefreshCw,
  Server,
  Trash2,
  X,
} from "lucide-react";
import { api, formatBytes } from "./api";
import { StatusBadge } from "./components/StatusBadge";
import type {
  AuditLogEntry,
  BuildDiagnostics,
  BuildRecord,
  ChainBuildRecord,
  DistroProfileDto,
  EnvImageRecord,
  LogEntry,
  MassRebuildRecord,
  MirrorRecord,
  OverviewStats,
  PackageSummary,
  PublicKeyMeta,
  ReproReport,
  SideTagSummary,
  TagRecord,
  TargetRecord,
  WebhookRecord,
  WorkerRecord,
} from "./types";

type NavKey =
  | "overview"
  | "packages"
  | "builds"
  | "submit"
  | "orchestration"
  | "distros"
  | "env"
  | "repos"
  | "workers";

const NAV_ITEMS: { key: NavKey; label: string; icon: typeof Activity }[] = [
  { key: "overview", label: "Overview", icon: Activity },
  { key: "packages", label: "Packages", icon: Box },
  { key: "builds", label: "Builds", icon: Package },
  { key: "submit", label: "Submit Build", icon: Plus },
  { key: "orchestration", label: "Chains & Mirrors", icon: GitBranch },
  { key: "distros", label: "Distros & Targets", icon: Layers },
  { key: "env", label: "Env Cache", icon: RefreshCw },
  { key: "repos", label: "Repos & Keys", icon: KeyRound },
  { key: "workers", label: "Workers & Hooks", icon: Server },
];

export function App() {
  const [nav, setNav] = useState<NavKey>("overview");
  const [stats, setStats] = useState<OverviewStats | null>(null);
  const [packages, setPackages] = useState<PackageSummary[]>([]);
  const [builds, setBuilds] = useState<BuildRecord[]>([]);
  const [profiles, setProfiles] = useState<DistroProfileDto[]>([]);
  const [tags, setTags] = useState<TagRecord[]>([]);
  const [targets, setTargets] = useState<TargetRecord[]>([]);
  const [envs, setEnvs] = useState<EnvImageRecord[]>([]);
  const [workers, setWorkers] = useState<WorkerRecord[]>([]);
  const [keys, setKeys] = useState<PublicKeyMeta[]>([]);
  const [webhooks, setWebhooks] = useState<WebhookRecord[]>([]);
  const [audit, setAudit] = useState<AuditLogEntry[]>([]);
  const [sideTags, setSideTags] = useState<SideTagSummary[]>([]);
  const [chains, setChains] = useState<ChainBuildRecord[]>([]);
  const [massRebuilds, setMassRebuilds] = useState<MassRebuildRecord[]>([]);
  const [mirrors, setMirrors] = useState<MirrorRecord[]>([]);
  const [selectedBuild, setSelectedBuild] = useState<BuildRecord | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  const loadAll = async () => {
    try {
      const [ov, pkgs, bs, ps, ts, tgs, es, ws, ks, whs, au, sts, chs, mrs, mirs] =
        await Promise.all([
          api.overview(),
          api.packages(),
          api.builds(),
          api.profiles(),
          api.tags(),
          api.targets(),
          api.envImages(),
          api.workers(),
          api.keys(),
          api.webhooks(),
          api.audit(),
          api.sideTags(),
          api.chains(),
          api.massRebuilds(),
          api.mirrors(),
        ]);
      setStats(ov);
      setPackages(pkgs);
      setBuilds(bs);
      setProfiles(ps);
      setTags(ts);
      setTargets(tgs);
      setEnvs(es);
      setWorkers(ws);
      setKeys(ks);
      setWebhooks(whs);
      setAudit(au);
      setSideTags(sts);
      setChains(chs);
      setMassRebuilds(mrs);
      setMirrors(mirs);
      if (selectedBuild) {
        const updated = bs.find((b) => b.id === selectedBuild.id);
        if (updated) setSelectedBuild(updated);
      }
    } catch (e) {
      setNotice((e as Error).message);
    }
  };

  useEffect(() => {
    loadAll();
    const timer = setInterval(loadAll, 2500);
    return () => clearInterval(timer);
  }, [selectedBuild?.id]);

  const flash = (msg: string) => {
    setNotice(msg);
    setTimeout(() => setNotice(null), 3500);
  };

  return (
    <div className="min-h-screen bg-white text-gray-900 flex">
      {/* Sidebar */}
      <aside className="w-60 shrink-0 border-r border-gray-200 bg-white flex flex-col">
        <div className="h-14 px-5 flex items-center gap-2 border-b border-gray-200">
          <div className="w-6 h-6 rounded-md bg-blue-600 text-white flex items-center justify-center font-mono text-xs font-bold">
            b
          </div>
          <span className="font-semibold tracking-tight text-gray-900">buildit</span>
          <span className="ml-auto text-[11px] font-mono text-gray-400">v0.1</span>
        </div>
        <nav className="p-3 space-y-0.5 flex-1">
          {NAV_ITEMS.map(({ key, label, icon: Icon }) => {
            const active = nav === key;
            return (
              <button
                key={key}
                onClick={() => setNav(key)}
                className={`w-full flex items-center gap-2.5 px-3 py-2 rounded-md text-sm transition-colors ${
                  active
                    ? "bg-blue-50 text-blue-700 font-medium"
                    : "text-gray-600 hover:bg-gray-50 hover:text-gray-900"
                }`}
              >
                <Icon className="w-4 h-4" />
                {label}
              </button>
            );
          })}
        </nav>
        <div className="p-4 border-t border-gray-200 text-xs text-gray-500">
          <div className="font-mono text-[11px] text-gray-400">default mode</div>
          <div className="mt-0.5 font-medium text-gray-700">repo-scratch (TUNA)</div>
        </div>
      </aside>

      {/* Main */}
      <main className="flex-1 min-w-0 flex flex-col bg-white">
        <header className="h-14 px-8 border-b border-gray-200 flex items-center justify-between">
          <h1 className="text-base font-semibold text-gray-900">
            {NAV_ITEMS.find((i) => i.key === nav)?.label}
          </h1>
          <div className="flex items-center gap-2">
            {notice && (
              <span className="text-xs px-2.5 py-1 rounded-md bg-blue-50 text-blue-700 border border-blue-200">
                {notice}
              </span>
            )}
            <button
              onClick={loadAll}
              className="inline-flex items-center gap-1.5 px-3 py-1.5 text-xs font-medium border border-gray-200 rounded-md hover:bg-gray-50 text-gray-700"
            >
              <RefreshCw className="w-3.5 h-3.5" />
              Refresh
            </button>
          </div>
        </header>

        <div className="p-8 max-w-6xl w-full space-y-6">
          {nav === "overview" && (
            <OverviewView
              stats={stats}
              builds={builds}
              workers={workers}
              onSelectBuild={setSelectedBuild}
              onNewBuild={() => setNav("submit")}
            />
          )}
          {nav === "packages" && (
            <PackagesView
              packages={packages}
              tags={tags}
              onRefresh={loadAll}
              onNotify={flash}
              onBuildPackage={() => setNav("submit")}
            />
          )}
          {nav === "builds" && (
            <BuildsView
              builds={builds}
              tags={tags}
              onSelect={setSelectedBuild}
              onRefresh={loadAll}
              onNotify={flash}
            />
          )}
          {nav === "submit" && (
            <SubmitView
              targets={targets}
              packages={packages}
              onSubmitted={async (b) => {
                await loadAll();
                setSelectedBuild(b);
                setNav("builds");
                flash(`Submitted ${b.nvr}`);
              }}
              onNotify={flash}
            />
          )}
          {nav === "orchestration" && (
            <OrchestrationView
              tags={tags}
              targets={targets}
              sideTags={sideTags}
              chains={chains}
              massRebuilds={massRebuilds}
              mirrors={mirrors}
              onRefresh={loadAll}
              onNotify={flash}
            />
          )}
          {nav === "distros" && (
            <DistrosView
              profiles={profiles}
              tags={tags}
              targets={targets}
              onRefresh={loadAll}
              onNotify={flash}
            />
          )}
          {nav === "env" && (
            <EnvCacheView envs={envs} onRefresh={loadAll} onNotify={flash} />
          )}
          {nav === "repos" && (
            <ReposKeysView profiles={profiles} keys={keys} onNotify={flash} />
          )}
          {nav === "workers" && (
            <WorkersHooksView
              workers={workers}
              webhooks={webhooks}
              targets={targets}
              audit={audit}
              onRefresh={loadAll}
              onNotify={flash}
            />
          )}
        </div>
      </main>

      {selectedBuild && (
        <BuildDetailDrawer
          build={selectedBuild}
          onClose={() => setSelectedBuild(null)}
          onRefresh={loadAll}
          onNotify={flash}
        />
      )}
    </div>
  );
}

function MetricCard({ label, value, sub }: { label: string; value: string; sub?: string }) {
  return (
    <div className="border border-gray-200 rounded-lg p-5 bg-white">
      <div className="text-xs font-medium text-gray-500">{label}</div>
      <div className="mt-2 text-2xl font-semibold tracking-tight text-gray-900">{value}</div>
      {sub && <div className="mt-1 text-xs text-gray-500">{sub}</div>}
    </div>
  );
}

function OverviewView({
  stats,
  builds,
  workers,
  onSelectBuild,
  onNewBuild,
}: {
  stats: OverviewStats | null;
  builds: BuildRecord[];
  workers: WorkerRecord[];
  onSelectBuild: (b: BuildRecord) => void;
  onNewBuild: () => void;
}) {
  return (
    <div className="space-y-6">
      <div className="grid grid-cols-1 md:grid-cols-4 gap-4">
        <MetricCard
          label="Total Builds"
          value={String(stats?.total_builds ?? 0)}
          sub={`${stats?.succeeded_builds ?? 0} succeeded · ${stats?.active_builds ?? 0} active`}
        />
        <MetricCard
          label="Env Cache Hit Rate"
          value={`${stats?.cache_hit_rate ?? 0}%`}
          sub={`${stats?.env_image_count ?? 0} cached images (${formatBytes(stats?.env_storage_bytes ?? 0)})`}
        />
        <MetricCard
          label="Online Workers"
          value={String(stats?.online_workers ?? 0)}
          sub={workers.map((w) => w.arch).join(", ") || "none"}
        />
        <MetricCard
          label="Distro Profiles"
          value={String(stats?.distro_count ?? 0)}
          sub="Fedora 44 · Alpine 3.24 · custom"
        />
      </div>

      <section className="border border-gray-200 rounded-lg bg-white overflow-hidden">
        <div className="px-5 py-3.5 border-b border-gray-200 flex items-center justify-between">
          <h2 className="text-sm font-semibold text-gray-900">Recent Builds</h2>
          <button
            onClick={onNewBuild}
            className="text-xs font-medium text-blue-600 hover:text-blue-700"
          >
            + Submit build
          </button>
        </div>
        <div className="overflow-x-auto">
          <table className="w-full text-sm">
            <thead className="bg-gray-50 text-gray-500 text-xs uppercase">
              <tr>
                <th className="text-left px-5 py-2.5 font-medium">NVR</th>
                <th className="text-left px-4 py-2.5 font-medium">Distro</th>
                <th className="text-left px-4 py-2.5 font-medium">Arch</th>
                <th className="text-left px-4 py-2.5 font-medium">Env Cache</th>
                <th className="text-left px-4 py-2.5 font-medium">State</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-gray-200">
              {builds.slice(0, 8).map((b) => (
                <tr
                  key={b.id}
                  onClick={() => onSelectBuild(b)}
                  className="hover:bg-gray-50 cursor-pointer"
                >
                  <td className="px-5 py-3 font-mono text-xs font-medium text-gray-900">
                    {b.nvr}
                    {b.is_scratch && (
                      <span className="ml-2 text-[10px] font-sans px-1.5 py-0.5 rounded bg-gray-100 text-gray-600">
                        scratch
                      </span>
                    )}
                  </td>
                  <td className="px-4 py-3 text-xs text-gray-600">{b.distro_profile_id}</td>
                  <td className="px-4 py-3 font-mono text-xs text-gray-600">
                    {b.arches.join(", ")}
                  </td>
                  <td className="px-4 py-3 text-xs text-gray-600">
                    {b.env_cache_hit === true ? "BUILDROOT HIT" : b.env_cache_hit === false ? "REBUILT" : "—"}
                  </td>
                  <td className="px-4 py-3">
                    <StatusBadge state={b.state} />
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </section>
    </div>
  );
}

function BuildsView({
  builds,
  tags,
  onSelect,
  onRefresh,
  onNotify,
}: {
  builds: BuildRecord[];
  tags: TagRecord[];
  onSelect: (b: BuildRecord) => void;
  onRefresh: () => void;
  onNotify: (m: string) => void;
}) {
  const [distroFilter, setDistroFilter] = useState("");
  const filtered = builds.filter((b) => !distroFilter || b.distro_profile_id === distroFilter);

  const promoteToStable = async (b: BuildRecord) => {
    const stableTag = tags.find(
      (t) => t.distro_profile_id === b.distro_profile_id && t.name.endsWith("-stable")
    );
    if (!stableTag) return;
    try {
      await api.promote(stableTag.name, b.id);
      onNotify(`Promoted ${b.nvr} -> ${stableTag.name}`);
      onRefresh();
    } catch (e) {
      onNotify((e as Error).message);
    }
  };

  return (
    <div className="space-y-4">
      <div className="flex items-center gap-3">
        <select
          value={distroFilter}
          onChange={(e) => setDistroFilter(e.target.value)}
          className="border border-gray-200 rounded-md px-3 py-1.5 text-sm bg-white"
        >
          <option value="">All distros</option>
          <option value="fedora-44">fedora-44</option>
          <option value="alpine-3.24">alpine-3.24</option>
        </select>
      </div>
      <div className="border border-gray-200 rounded-lg overflow-hidden bg-white">
        <table className="w-full text-sm">
          <thead className="bg-gray-50 text-gray-500 text-xs uppercase">
            <tr>
              <th className="text-left px-5 py-2.5 font-medium">NVR</th>
              <th className="text-left px-4 py-2.5 font-medium">Target</th>
              <th className="text-left px-4 py-2.5 font-medium">Tags</th>
              <th className="text-left px-4 py-2.5 font-medium">Cache</th>
              <th className="text-left px-4 py-2.5 font-medium">State</th>
              <th className="text-right px-5 py-2.5 font-medium">Actions</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-gray-200">
            {filtered.map((b) => (
              <tr key={b.id} className="hover:bg-gray-50">
                <td
                  onClick={() => onSelect(b)}
                  className="px-5 py-3 font-mono text-xs font-medium text-blue-600 cursor-pointer"
                >
                  {b.nvr}
                </td>
                <td className="px-4 py-3 text-xs text-gray-600">{b.target_name}</td>
                <td className="px-4 py-3 text-xs text-gray-600">
                  {b.tags.length ? b.tags.join(", ") : b.is_scratch ? "(scratch)" : "—"}
                </td>
                <td className="px-4 py-3 font-mono text-xs text-gray-600">
                  {b.env_cache_hit === true ? "HIT" : b.env_cache_hit === false ? "MISS" : "—"}
                </td>
                <td className="px-4 py-3">
                  <StatusBadge state={b.state} />
                </td>
                <td className="px-5 py-3 text-right space-x-2">
                  {!b.is_scratch && b.state === "succeeded" && (
                    <button
                      onClick={() => promoteToStable(b)}
                      className="text-xs font-medium text-gray-700 border border-gray-200 rounded px-2 py-1 hover:bg-gray-50"
                    >
                      Promote
                    </button>
                  )}
                  <button
                    onClick={() => onSelect(b)}
                    className="text-xs font-medium text-blue-600 hover:text-blue-700"
                  >
                    Inspect
                  </button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  );
}

function PackagesView({
  packages,
  tags,
  onRefresh,
  onNotify,
  onBuildPackage,
}: {
  packages: PackageSummary[];
  tags: TagRecord[];
  onRefresh: () => void;
  onNotify: (m: string) => void;
  onBuildPackage: () => void;
}) {
  const [name, setName] = useState("");
  const [repoUrl, setRepoUrl] = useState("");
  const [defaultRef, setDefaultRef] = useState("main");
  const [description, setDescription] = useState("");
  const [bindTag, setBindTag] = useState(tags[0]?.name ?? "f44-candidate");

  const handleCreate = async (e: React.FormEvent) => {
    e.preventDefault();
    try {
      await api.createPackage({
        name,
        description,
        upstream_repo_url: repoUrl,
        default_ref: defaultRef,
        owner: "admin",
      });
      setName("");
      setRepoUrl("");
      setDescription("");
      onNotify("Package registered");
      onRefresh();
    } catch (err) {
      onNotify((err as Error).message);
    }
  };

  return (
    <div className="space-y-6">
      <div className="border border-gray-200 rounded-lg overflow-hidden bg-white">
        <div className="px-5 py-3 border-b border-gray-200 flex items-center justify-between">
          <h2 className="text-sm font-semibold text-gray-900">Registered Packages</h2>
          <button
            onClick={onBuildPackage}
            className="text-xs font-medium text-blue-600 hover:text-blue-700"
          >
            + Submit build
          </button>
        </div>
        <table className="w-full text-sm">
          <thead className="bg-gray-50 text-gray-500 text-xs uppercase">
            <tr>
              <th className="text-left px-5 py-2.5 font-medium">Package</th>
              <th className="text-left px-4 py-2.5 font-medium">Upstream Repo</th>
              <th className="text-left px-4 py-2.5 font-medium">Distros</th>
              <th className="text-left px-4 py-2.5 font-medium">Allowed Tags</th>
              <th className="text-left px-4 py-2.5 font-medium">Builds</th>
              <th className="text-right px-5 py-2.5 font-medium">Allow in Tag</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-gray-200">
            {packages.map((p) => (
              <tr key={p.id} className="hover:bg-gray-50">
                <td className="px-5 py-3">
                  <div className="font-mono text-xs font-semibold text-gray-900">{p.name}</div>
                  {p.description && <div className="text-[11px] text-gray-500">{p.description}</div>}
                </td>
                <td className="px-4 py-3 font-mono text-[11px] text-gray-600 truncate max-w-xs">
                  {p.upstream_repo_url} ({p.default_ref})
                </td>
                <td className="px-4 py-3 font-mono text-xs text-gray-600">
                  {p.distros.length ? p.distros.join(", ") : "—"}
                </td>
                <td className="px-4 py-3 font-mono text-[11px] text-gray-600">
                  {p.allowed_tags.length ? p.allowed_tags.join(", ") : "—"}
                </td>
                <td className="px-4 py-3 font-mono text-xs text-gray-700">
                  {p.succeeded_count}/{p.build_count}
                </td>
                <td className="px-5 py-3 text-right">
                  <div className="inline-flex items-center gap-1.5">
                    <select
                      value={bindTag}
                      onChange={(e) => setBindTag(e.target.value)}
                      className="border border-gray-200 rounded px-1.5 py-1 text-[11px] bg-white"
                    >
                      {tags.map((t) => (
                        <option key={t.id} value={t.name}>
                          {t.name}
                        </option>
                      ))}
                    </select>
                    <button
                      onClick={async () => {
                        await api.addTagPackage(bindTag, {
                          package_name: p.name,
                          owner: p.owner,
                          blocked: false,
                        });
                        onNotify(`Allowed ${p.name} in ${bindTag}`);
                        onRefresh();
                      }}
                      className="px-2 py-1 text-[11px] border border-gray-200 rounded hover:bg-gray-50"
                    >
                      Add
                    </button>
                  </div>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>

      <form onSubmit={handleCreate} className="border border-gray-200 rounded-lg p-5 bg-white space-y-3">
        <h3 className="text-sm font-semibold">Register Package</h3>
        <div className="grid grid-cols-1 md:grid-cols-4 gap-3">
          <input
            value={name}
            onChange={(e) => setName(e.target.value)}
            placeholder="name (e.g. hello)"
            className="border border-gray-200 rounded-md px-3 py-1.5 text-xs font-mono"
            required
          />
          <input
            value={repoUrl}
            onChange={(e) => setRepoUrl(e.target.value)}
            placeholder="https://github.com/..."
            className="border border-gray-200 rounded-md px-3 py-1.5 text-xs font-mono md:col-span-2"
            required
          />
          <input
            value={defaultRef}
            onChange={(e) => setDefaultRef(e.target.value)}
            placeholder="default ref"
            className="border border-gray-200 rounded-md px-3 py-1.5 text-xs font-mono"
          />
        </div>
        <div className="flex gap-3">
          <input
            value={description}
            onChange={(e) => setDescription(e.target.value)}
            placeholder="Short description"
            className="flex-1 border border-gray-200 rounded-md px-3 py-1.5 text-xs"
          />
          <button
            type="submit"
            className="px-3.5 py-1.5 rounded-md bg-blue-600 text-white text-xs font-medium hover:bg-blue-700"
          >
            Save Package
          </button>
        </div>
      </form>
    </div>
  );
}

function SubmitView({
  targets,
  packages,
  onSubmitted,
  onNotify,
}: {
  targets: TargetRecord[];
  packages: PackageSummary[];
  onSubmitted: (b: BuildRecord) => Promise<void>;
  onNotify: (m: string) => void;
}) {
  const [mode, setMode] = useState<"git" | "upload">("git");
  const [targetName, setTargetName] = useState(targets[0]?.name ?? "alpine-3.24-release");
  const [packageName, setPackageName] = useState("samplepkg");
  const [nvr, setNvr] = useState("samplepkg-0.1.0-r1");
  const [sourceUri, setSourceUri] = useState("https://git.example.com/org/samplepkg.git");
  const [sourceRef, setSourceRef] = useState("v0.1.0");
  const [deps, setDeps] = useState("");
  const [isScratch, setIsScratch] = useState(false);
  const [file, setFile] = useState<File | null>(null);

  const pickPackage = (pkgName: string) => {
    const found = packages.find((p) => p.name === pkgName);
    setPackageName(pkgName);
    if (found) {
      if (found.upstream_repo_url) setSourceUri(found.upstream_repo_url);
      if (found.default_ref) setSourceRef(found.default_ref);
    }
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    try {
      if (mode === "git") {
        const b = await api.submitBuild({
          target_name: targetName,
          package_name: packageName,
          nvr,
          source_uri: sourceUri,
          source_ref: sourceRef,
          arches: [],
          build_deps: deps.split(",").map((s) => s.trim()).filter(Boolean),
          is_scratch: isScratch,
        });
        await onSubmitted(b);
      } else {
        if (!file) return onNotify("Please select a .src.rpm or tarball file");
        const fd = new FormData();
        fd.append("target_name", targetName);
        fd.append("package_name", packageName);
        fd.append("nvr", nvr);
        fd.append("is_scratch", String(isScratch));
        fd.append("file", file);
        const b = await api.uploadBuild(fd);
        await onSubmitted(b);
      }
    } catch (err) {
      onNotify((err as Error).message);
    }
  };

  return (
    <div className="max-w-2xl border border-gray-200 rounded-lg p-6 bg-white space-y-5">
      <div className="flex gap-2 border-b border-gray-200 pb-3">
        {(["git", "upload"] as const).map((m) => (
          <button
            key={m}
            type="button"
            onClick={() => setMode(m)}
            className={`px-3 py-1.5 text-xs font-medium rounded-md ${
              mode === m ? "bg-blue-50 text-blue-700" : "text-gray-600 hover:bg-gray-50"
            }`}
          >
            {m === "git" ? "Git Repository" : "Upload Source Package"}
          </button>
        ))}
      </div>

      <form onSubmit={handleSubmit} className="space-y-4">
        <div className="grid grid-cols-2 gap-4">
          <label className="block text-xs font-medium text-gray-700">
            Target
            <select
              value={targetName}
              onChange={(e) => setTargetName(e.target.value)}
              className="mt-1 w-full border border-gray-200 rounded-md px-3 py-2 text-sm bg-white"
            >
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

        <label className="block text-xs font-medium text-gray-700">
          Package Name
          <input
            value={packageName}
            onChange={(e) => setPackageName(e.target.value)}
            className="mt-1 w-full border border-gray-200 rounded-md px-3 py-2 text-sm font-mono"
            required
          />
        </label>

        <label className="block text-xs font-medium text-gray-700">
          NVR (Name-Version-Release)
          <input
            value={nvr}
            onChange={(e) => setNvr(e.target.value)}
            className="mt-1 w-full border border-gray-200 rounded-md px-3 py-2 text-sm font-mono"
            required
          />
        </label>

        {mode === "git" ? (
          <>
            <label className="block text-xs font-medium text-gray-700">
              Git URL
              <input
                value={sourceUri}
                onChange={(e) => setSourceUri(e.target.value)}
                className="mt-1 w-full border border-gray-200 rounded-md px-3 py-2 text-sm font-mono"
                required
              />
            </label>
            <div className="grid grid-cols-2 gap-4">
              <label className="block text-xs font-medium text-gray-700">
                Branch / Tag / Commit
                <input
                  value={sourceRef}
                  onChange={(e) => setSourceRef(e.target.value)}
                  className="mt-1 w-full border border-gray-200 rounded-md px-3 py-2 text-sm font-mono"
                />
              </label>
              <label className="block text-xs font-medium text-gray-700">
                Build Deps (comma separated)
                <input
                  value={deps}
                  onChange={(e) => setDeps(e.target.value)}
                  className="mt-1 w-full border border-gray-200 rounded-md px-3 py-2 text-sm font-mono"
                />
              </label>
            </div>
          </>
        ) : (
          <label className="block text-xs font-medium text-gray-700">
            Source Package (`.src.rpm` / `APKBUILD` tarball)
            <input
              type="file"
              onChange={(e) => setFile(e.target.files?.[0] ?? null)}
              className="mt-1 w-full border border-gray-200 rounded-md px-3 py-2 text-sm"
            />
          </label>
        )}

        <label className="flex items-center gap-2 text-xs text-gray-700">
          <input
            type="checkbox"
            checked={isScratch}
            onChange={(e) => setIsScratch(e.target.checked)}
          />
          Scratch build（试构建：不签名、不占正式 NVR、不入正式源）
        </label>

        <button
          type="submit"
          className="px-4 py-2 rounded-md bg-blue-600 text-white text-sm font-medium hover:bg-blue-700"
        >
          Submit Build
        </button>
      </form>
    </div>
  );
}

function DistrosView({
  profiles,
  tags,
  targets,
  onRefresh,
  onNotify,
}: {
  profiles: DistroProfileDto[];
  tags: TagRecord[];
  targets: TargetRecord[];
  onRefresh: () => void;
  onNotify: (m: string) => void;
}) {
  const [yaml, setYaml] = useState("");
  const importYaml = async () => {
    try {
      const dto = await api.importProfile(yaml);
      setYaml("");
      onNotify(`Imported profile ${dto.id}`);
      onRefresh();
    } catch (e) {
      onNotify((e as Error).message);
    }
  };

  return (
    <div className="space-y-6">
      <div className="grid grid-cols-1 md:grid-cols-3 gap-4">
        {profiles.map((p) => (
          <div key={p.id} className="border border-gray-200 rounded-lg p-5 bg-white space-y-2">
            <div className="flex items-center justify-between">
              <span className="font-semibold text-sm text-gray-900">{p.display_name}</span>
              <span className="text-[11px] font-mono px-2 py-0.5 rounded bg-gray-100 text-gray-700">
                {p.family}
              </span>
            </div>
            <div className="text-xs text-gray-500 font-mono">
              mode: {p.buildroot.mode} · arches: {p.arches.join(", ")}
            </div>
            <div className="text-xs text-gray-500 truncate">
              {p.repositories[0]?.url_template}
            </div>
          </div>
        ))}
      </div>

      <div className="grid grid-cols-1 md:grid-cols-2 gap-6">
        <div className="border border-gray-200 rounded-lg overflow-hidden">
          <div className="px-5 py-3 border-b border-gray-200 text-sm font-semibold">Tags</div>
          <div className="divide-y divide-gray-200">
            {tags.map((t) => (
              <div key={t.id} className="px-5 py-2.5 flex items-center justify-between text-xs">
                <div>
                  <div className="font-mono font-medium text-gray-900">{t.name}</div>
                  <div className="text-gray-500">{t.description}</div>
                </div>
                <span className="text-gray-500 font-mono">
                  {t.parent_tags.length ? `← ${t.parent_tags.join(", ")}` : "root"}
                </span>
              </div>
            ))}
          </div>
        </div>
        <div className="border border-gray-200 rounded-lg overflow-hidden">
          <div className="px-5 py-3 border-b border-gray-200 text-sm font-semibold">Targets</div>
          <div className="divide-y divide-gray-200">
            {targets.map((tg) => (
              <div key={tg.id} className="px-5 py-2.5 text-xs space-y-0.5">
                <div className="font-mono font-medium text-gray-900">{tg.name}</div>
                <div className="text-gray-500 font-mono">
                  {tg.build_tag} → {tg.dest_tag} ({tg.enabled_arches.join(", ")})
                </div>
              </div>
            ))}
          </div>
        </div>
      </div>

      <div className="border border-gray-200 rounded-lg p-5 space-y-3">
        <h3 className="text-sm font-semibold">Import Custom Distro Profile (YAML)</h3>
        <textarea
          value={yaml}
          onChange={(e) => setYaml(e.target.value)}
          rows={5}
          placeholder="Paste declarative DistroProfile YAML (see profiles/example-custom.yaml)"
          className="w-full border border-gray-200 rounded-md p-3 font-mono text-xs bg-gray-50"
        />
        <button
          onClick={importYaml}
          className="px-3 py-1.5 rounded-md bg-blue-600 text-white text-xs font-medium hover:bg-blue-700"
        >
          Validate & Import
        </button>
      </div>
    </div>
  );
}

function EnvCacheView({
  envs,
  onRefresh,
  onNotify,
}: {
  envs: EnvImageRecord[];
  onRefresh: () => void;
  onNotify: (m: string) => void;
}) {
  const runGc = async (dry: boolean) => {
    const res = await api.gcEnv(dry);
    onNotify(
      dry
        ? `GC dry-run: ${res.reclaimable_count} reclaimable`
        : `GC removed ${res.reclaimable_count} unused images`
    );
    onRefresh();
  };

  return (
    <div className="space-y-4">
      <div className="flex items-center justify-end gap-2">
        <button
          onClick={async () => {
            const res = await api.warmEnv();
            onNotify(`Pre-warmed ${res.warmed.length} base images`);
            onRefresh();
          }}
          className="px-3 py-1.5 text-xs border border-blue-200 bg-blue-50 text-blue-700 rounded-md hover:bg-blue-100"
        >
          Pre-warm Base Images
        </button>
        <button
          onClick={() => runGc(true)}
          className="px-3 py-1.5 text-xs border border-gray-200 rounded-md hover:bg-gray-50"
        >
          GC Dry-Run
        </button>
        <button
          onClick={() => runGc(false)}
          className="inline-flex items-center gap-1 px-3 py-1.5 text-xs border border-gray-200 rounded-md hover:bg-gray-50 text-rose-600"
        >
          <Trash2 className="w-3.5 h-3.5" />
          Run GC
        </button>
      </div>
      <div className="border border-gray-200 rounded-lg overflow-hidden">
        <table className="w-full text-sm">
          <thead className="bg-gray-50 text-gray-500 text-xs uppercase">
            <tr>
              <th className="text-left px-5 py-2.5 font-medium">Layer / Key</th>
              <th className="text-left px-4 py-2.5 font-medium">Distro / Arch</th>
              <th className="text-left px-4 py-2.5 font-medium">Mode</th>
              <th className="text-left px-4 py-2.5 font-medium">Hits</th>
              <th className="text-left px-4 py-2.5 font-medium">Size</th>
              <th className="text-right px-5 py-2.5 font-medium">Pin</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-gray-200">
            {envs.map((e) => (
              <tr key={e.env_key} className="hover:bg-gray-50">
                <td className="px-5 py-3">
                  <div className="flex items-center gap-2">
                    <span className="text-[10px] font-mono px-1.5 py-0.5 rounded bg-gray-100 text-gray-700">
                      {e.layer_kind}
                    </span>
                    <span className="font-mono text-xs text-gray-900">
                      {e.env_key.slice(0, 16)}
                    </span>
                  </div>
                </td>
                <td className="px-4 py-3 font-mono text-xs text-gray-600">
                  {e.distro_profile_id} / {e.arch}
                </td>
                <td className="px-4 py-3 text-xs text-gray-600">{e.buildroot_mode}</td>
                <td className="px-4 py-3 font-mono text-xs text-gray-700">{e.hit_count}</td>
                <td className="px-4 py-3 font-mono text-xs text-gray-600">
                  {formatBytes(e.size_bytes)}
                </td>
                <td className="px-5 py-3 text-right">
                  <button
                    onClick={async () => {
                      await api.pinEnv(e.env_key, !e.pinned);
                      onRefresh();
                    }}
                    className={`inline-flex items-center gap-1 text-xs px-2 py-1 rounded border ${
                      e.pinned
                        ? "border-blue-200 bg-blue-50 text-blue-700"
                        : "border-gray-200 text-gray-600 hover:bg-gray-50"
                    }`}
                  >
                    <Pin className="w-3 h-3" />
                    {e.pinned ? "Pinned" : "Pin"}
                  </button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  );
}

function ReposKeysView({
  profiles,
  keys,
  onNotify,
}: {
  profiles: DistroProfileDto[];
  keys: PublicKeyMeta[];
  onNotify: (m: string) => void;
}) {
  const copy = async (text: string) => {
    await navigator.clipboard.writeText(text);
    onNotify("Copied to clipboard");
  };

  return (
    <div className="space-y-6">
      <div className="grid grid-cols-1 md:grid-cols-2 gap-4">
        {profiles.map((p) => {
          const profileKey = p.id.includes(p.version) ? p.id : `${p.id}-${p.version}`;
          const snippet =
            p.family === "rpm"
              ? `[buildit-${profileKey}]\nname=buildit ${p.display_name}\nbaseurl=${window.location.origin}/repo/${profileKey}/f44-stable/\nenabled=1\ngpgcheck=1\ngpgkey=${window.location.origin}/keys/dev-gpg-rpm.pub`
              : `${window.location.origin}/repo/${profileKey}/${profileKey}-stable\n# TUNA upstream mirror:\nhttps://mirrors.tuna.tsinghua.edu.cn/alpine/v${p.version}/main`;
          return (
            <div key={p.id} className="border border-gray-200 rounded-lg p-5 space-y-3 min-w-0">
              <div className="flex items-center justify-between gap-3">
                <span className="text-sm font-semibold truncate">{p.display_name}</span>
                <button
                  onClick={() => copy(snippet)}
                  className="inline-flex shrink-0 items-center gap-1 text-xs text-gray-600 hover:text-gray-900"
                >
                  <Copy className="w-3.5 h-3.5" />
                  Copy
                </button>
              </div>
              <pre className="bg-gray-50 border border-gray-200 rounded-md p-3 font-mono text-[11px] overflow-x-auto text-gray-700">
                {snippet}
              </pre>
            </div>
          );
        })}
      </div>

      <div className="border border-gray-200 rounded-lg overflow-hidden">
        <div className="px-5 py-3 border-b border-gray-200 text-sm font-semibold">
          Signing Public Keys (private keys stay isolated in buildit-signer)
        </div>
        <div className="divide-y divide-gray-200">
          {keys.length === 0 ? (
            <div className="px-5 py-4 text-xs text-gray-500">
              No public keys discovered. Run <code>./scripts/gen-dev-keys.sh</code>.
            </div>
          ) : (
            keys.map((k) => (
              <div key={k.id} className="px-5 py-3 flex items-center justify-between text-xs">
                <div>
                  <div className="font-medium text-gray-900">
                    {k.name}{" "}
                    <span className="ml-2 font-mono text-[10px] px-1.5 py-0.5 rounded bg-gray-100">
                      {k.algo}
                    </span>
                  </div>
                  <div className="font-mono text-gray-500 mt-0.5">fp: {k.fingerprint}</div>
                </div>
                <a
                  href={`/keys/${k.id}.pub`}
                  target="_blank"
                  rel="noreferrer"
                  className="text-blue-600 hover:text-blue-700 font-medium"
                >
                  Download .pub
                </a>
              </div>
            ))
          )}
        </div>
      </div>
    </div>
  );
}
function WorkersHooksView({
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
  const [name, setName] = useState("samplepkg-github");
  const [repoUrl, setRepoUrl] = useState("https://git.example.com/org/samplepkg");
  const [secret, setSecret] = useState("dev-webhook-secret");

  return (
    <div className="space-y-6">
      <div className="border border-gray-200 rounded-lg overflow-hidden">
        <div className="px-5 py-3 border-b border-gray-200 text-sm font-semibold">
          Multi-Arch Workers
        </div>
        <div className="divide-y divide-gray-200">
          {workers.map((w) => (
            <div key={w.id} className="px-5 py-3 flex items-center justify-between text-xs">
              <div>
                <div className="font-mono font-medium text-gray-900">{w.name}</div>
                <div className="text-gray-500">
                  runtime: {w.runtime_kind} · concurrency: {w.concurrency}
                </div>
              </div>
              <div className="flex items-center gap-3">
                <span className="font-mono px-2 py-0.5 rounded bg-gray-100 text-gray-700">
                  {w.arch}
                </span>
                <span className="px-2 py-0.5 rounded-full bg-emerald-50 text-emerald-700 border border-emerald-200">
                  {w.status}
                </span>
              </div>
            </div>
          ))}
        </div>
      </div>

      <div className="border border-gray-200 rounded-lg p-5 space-y-3">
        <h3 className="text-sm font-semibold">Webhooks (GitHub / GitLab / Gitea)</h3>
        <div className="grid grid-cols-1 md:grid-cols-3 gap-3">
          <input
            value={name}
            onChange={(e) => setName(e.target.value)}
            className="border border-gray-200 rounded-md px-3 py-1.5 text-xs"
            placeholder="Webhook name"
          />
          <input
            value={repoUrl}
            onChange={(e) => setRepoUrl(e.target.value)}
            className="border border-gray-200 rounded-md px-3 py-1.5 text-xs font-mono"
            placeholder="Repo URL"
          />
          <input
            value={secret}
            onChange={(e) => setSecret(e.target.value)}
            className="border border-gray-200 rounded-md px-3 py-1.5 text-xs font-mono"
            placeholder="Secret"
          />
        </div>
        <button
          onClick={async () => {
            await api.createWebhook({
              name,
              provider: "github",
              repo_url: repoUrl,
              branch_pattern: "main",
              target_name: targets[0]?.name ?? "alpine-3.24-release",
              secret,
              scratch_on_pr: true,
            });
            onNotify("Webhook created");
            onRefresh();
          }}
          className="px-3 py-1.5 rounded-md bg-blue-600 text-white text-xs font-medium hover:bg-blue-700"
        >
          Add GitHub Webhook
        </button>
        {webhooks.map((wh) => (
          <div key={wh.id} className="text-xs font-mono text-gray-600 bg-gray-50 p-2 rounded border border-gray-200">
            POST /api/v1/webhooks/{wh.provider}/{wh.id} → {wh.target_name}
          </div>
        ))}
      </div>

      <div className="border border-gray-200 rounded-lg overflow-hidden">
        <div className="px-5 py-3 border-b border-gray-200 text-sm font-semibold">Audit Log</div>
        <div className="divide-y divide-gray-200 max-h-60 overflow-y-auto">
          {audit.length === 0 ? (
            <div className="px-5 py-3 text-xs text-gray-500">No audit events yet.</div>
          ) : (
            audit.map((a) => (
              <div key={a.id} className="px-5 py-2 text-xs flex items-center justify-between">
                <span className="font-mono text-gray-700">
                  {a.actor} · {a.action} · {a.resource_id}
                </span>
                <span className="text-gray-400">{new Date(a.created_at).toLocaleTimeString()}</span>
              </div>
            ))
          )}
        </div>
      </div>
    </div>
  );
}
function BuildDetailDrawer({
  build,
  onClose,
  onRefresh,
  onNotify,
}: {
  build: BuildRecord;
  onClose: () => void;
  onRefresh: () => void;
  onNotify: (m: string) => void;
}) {
  const [tab, setTab] = useState<
    "logs" | "artifacts" | "manifest" | "supply_chain" | "dockerfiles"
  >("logs");
  const [logs, setLogs] = useState<LogEntry[]>([]);
  const [diag, setDiag] = useState<BuildDiagnostics | null>(null);
  const [repros, setRepros] = useState<ReproReport[]>([]);

  useEffect(() => {
    setLogs([]);
    api.diagnostics(build.id).then(setDiag).catch(() => {});
    api.reproReports(build.id).then(setRepros).catch(() => {});
    const es = new EventSource(`/api/v1/builds/${build.id}/logs/stream`);
    es.onmessage = (evt) => {
      try {
        const entry = JSON.parse(evt.data) as LogEntry;
        setLogs((prev) => (prev.some((l) => l.id === entry.id) ? prev : [...prev, entry]));
      } catch {
        // ignore malformed line
      }
    };
    return () => es.close();
  }, [build.id]);

  return (
    <div className="fixed inset-0 z-50 bg-black/20 flex justify-end">
      <div className="w-full max-w-2xl bg-white border-l border-gray-200 h-full flex flex-col">
        <div className="px-6 py-4 border-b border-gray-200 flex items-center justify-between">
          <div>
            <div className="flex items-center gap-2">
              <span className="font-mono text-sm font-semibold">{build.nvr}</span>
              <StatusBadge state={build.state} />
            </div>
            <div className="text-xs text-gray-500 mt-0.5 font-mono">
              {build.distro_profile_id} · {build.arches.join(", ")} · {build.target_name}
              {build.source_commit ? ` · ${build.source_commit.slice(0, 7)}` : ""}
            </div>
          </div>
          <div className="flex items-center gap-2">
            <button
              onClick={async () => {
                await api.rebuild(build.id);
                onNotify("Triggered scratch rebuild");
                onRefresh();
              }}
              className="px-2.5 py-1 text-xs border border-gray-200 rounded hover:bg-gray-50"
            >
              Rebuild
            </button>
            <button onClick={onClose} className="p-1 text-gray-400 hover:text-gray-700">
              <X className="w-4 h-4" />
            </button>
          </div>
        </div>

        <div className="px-6 border-b border-gray-200 flex gap-5 overflow-x-auto">
          {(["logs", "artifacts", "manifest", "supply_chain", "dockerfiles"] as const).map((t) => (
            <button
              key={t}
              onClick={() => setTab(t)}
              className={`py-2.5 text-xs font-medium border-b-2 transition-colors whitespace-nowrap ${
                tab === t
                  ? "border-blue-600 text-blue-600"
                  : "border-transparent text-gray-500 hover:text-gray-900"
              }`}
            >
              {t === "logs"
                ? "Live Logs (SSE)"
                : t === "artifacts"
                ? `Artifacts (${build.artifacts.length})`
                : t === "manifest"
                ? "Manifest"
                : t === "supply_chain"
                ? "SBOM / Repro / Diag"
                : "Dockerfiles"}
            </button>
          ))}
        </div>

        <div className="p-6 overflow-y-auto flex-1 bg-white">
          {tab === "logs" && (
            <div className="bg-gray-50 border border-gray-200 rounded-md p-4 font-mono text-xs space-y-1">
              {logs.length === 0 ? (
                <div className="text-gray-400">Waiting for logs...</div>
              ) : (
                logs.map((l) => (
                  <div key={l.id} className="whitespace-pre-wrap text-gray-800">
                    <span className="text-gray-400 mr-2">[{l.stage}]</span>
                    {l.line}
                  </div>
                ))
              )}
            </div>
          )}

          {tab === "artifacts" && (
            <div className="border border-gray-200 rounded-md divide-y divide-gray-200">
              {build.artifacts.length === 0 ? (
                <div className="p-4 text-xs text-gray-500">No artifacts uploaded yet.</div>
              ) : (
                build.artifacts.map((a) => (
                  <div key={a.filename} className="p-3.5 flex items-center justify-between gap-4 text-xs">
                    <div className="min-w-0">
                      <div className="font-mono font-medium text-gray-900 truncate">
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
                      <div className="font-mono text-[11px] text-gray-500 mt-0.5 truncate">
                        {a.arch} · {formatBytes(a.size_bytes)} · sha256:{a.sha256.slice(0, 16)}
                      </div>
                    </div>
                    <a
                      href={a.download_url}
                      className="shrink-0 text-blue-600 hover:text-blue-700 font-medium"
                    >
                      Download
                    </a>
                  </div>
                ))
              )}
            </div>
          )}

          {tab === "manifest" && (
            <pre className="bg-gray-50 border border-gray-200 rounded-md p-4 font-mono text-[11px] overflow-x-auto text-gray-800">
              {build.manifest ? JSON.stringify(build.manifest, null, 2) : "Manifest pending..."}
            </pre>
          )}

          {tab === "supply_chain" && (
            <div className="space-y-4 text-xs">
              <div className="border border-gray-200 rounded-md p-4 space-y-2">
                <div className="font-semibold text-gray-800">Supply Chain Attestations</div>
                <div className="flex flex-wrap gap-2">
                  <a
                    href={`/api/v1/builds/${build.id}/sbom?format=spdx`}
                    target="_blank"
                    rel="noreferrer"
                    className="px-3 py-1.5 rounded border border-gray-200 hover:bg-gray-50 text-blue-600 font-medium"
                  >
                    SPDX 2.3 SBOM
                  </a>
                  <a
                    href={`/api/v1/builds/${build.id}/sbom?format=cyclonedx`}
                    target="_blank"
                    rel="noreferrer"
                    className="px-3 py-1.5 rounded border border-gray-200 hover:bg-gray-50 text-blue-600 font-medium"
                  >
                    CycloneDX 1.5 SBOM
                  </a>
                  <a
                    href={`/api/v1/builds/${build.id}/provenance`}
                    target="_blank"
                    rel="noreferrer"
                    className="px-3 py-1.5 rounded border border-gray-200 hover:bg-gray-50 text-blue-600 font-medium"
                  >
                    SLSA v1.0 Provenance
                  </a>
                </div>
              </div>

              <div className="border border-gray-200 rounded-md p-4 space-y-2">
                <div className="flex items-center justify-between">
                  <span className="font-semibold text-gray-800">Reproducibility Verification</span>
                  <button
                    onClick={async () => {
                      await api.verifyRepro(build.id);
                      onNotify("Scheduled verification rebuild");
                      onRefresh();
                    }}
                    className="px-2.5 py-1 rounded bg-blue-600 text-white font-medium hover:bg-blue-700"
                  >
                    Verify Reproducibility
                  </button>
                </div>
                {repros.length === 0 ? (
                  <div className="text-gray-500">No verification reports yet.</div>
                ) : (
                  repros.map((r) => (
                    <div key={r.id} className="bg-gray-50 border border-gray-200 rounded p-2.5 font-mono">
                      <div className={r.reproducible ? "text-emerald-700" : "text-rose-700"}>
                        {r.summary}
                      </div>
                      {r.diffoscope_output && (
                        <pre className="mt-2 text-[10px] overflow-x-auto">{r.diffoscope_output}</pre>
                      )}
                    </div>
                  ))
                )}
              </div>

              {diag && (
                <div className="border border-gray-200 rounded-md p-4 space-y-2">
                  <div className="font-semibold text-gray-800">Diagnostics & Dep Diff</div>
                  {diag.last_good_nvr && (
                    <div className="text-gray-600">
                      Compared vs last good: <span className="font-mono">{diag.last_good_nvr}</span>
                    </div>
                  )}
                  {(diag.deps_added.length > 0 || diag.deps_removed.length > 0) && (
                    <div className="font-mono text-[11px] bg-gray-50 p-2 rounded border border-gray-200">
                      {diag.deps_added.length > 0 && (
                        <div className="text-emerald-700">+ {diag.deps_added.join(", ")}</div>
                      )}
                      {diag.deps_removed.length > 0 && (
                        <div className="text-rose-700">- {diag.deps_removed.join(", ")}</div>
                      )}
                    </div>
                  )}
                  {diag.detected_issues.map((iss, i) => (
                    <div key={i} className="text-amber-700 bg-amber-50 border border-amber-200 rounded p-2">
                      {iss}
                    </div>
                  ))}
                </div>
              )}
            </div>
          )}

          {tab === "dockerfiles" && (
            <div className="space-y-4">
              <div>
                <div className="text-xs font-semibold text-gray-700 mb-1">
                  Base Image Dockerfile (repo-scratch → FROM scratch)
                </div>
                <pre className="bg-gray-50 border border-gray-200 rounded-md p-3 font-mono text-[11px] overflow-x-auto">
                  {build.base_dockerfile ?? "Not rendered yet"}
                </pre>
              </div>
              <div>
                <div className="text-xs font-semibold text-gray-700 mb-1">
                  Buildroot Image Dockerfile (layered BuildDeps)
                </div>
                <pre className="bg-gray-50 border border-gray-200 rounded-md p-3 font-mono text-[11px] overflow-x-auto">
                  {build.buildroot_dockerfile ?? "Not rendered yet"}
                </pre>
              </div>
            </div>
          )}
        </div>
      </div>
    </div>
  );
}

function OrchestrationView({
  tags,
  targets,
  sideTags,
  chains,
  massRebuilds,
  mirrors,
  onRefresh,
  onNotify,
}: {
  tags: TagRecord[];
  targets: TargetRecord[];
  sideTags: SideTagSummary[];
  chains: ChainBuildRecord[];
  massRebuilds: MassRebuildRecord[];
  mirrors: MirrorRecord[];
  onRefresh: () => void;
  onNotify: (m: string) => void;
}) {
  const [baseTag, setBaseTag] = useState(tags[0]?.name ?? "f44-candidate");
  const [mrName, setMrName] = useState("toolchain-rebuild-1");
  const [mrTarget, setMrTarget] = useState(targets[0]?.name ?? "f44-release");
  const [mirrorName, setMirrorName] = useState("cn-tuna-edge");
  const [mirrorRegion, setMirrorRegion] = useState("ap-east");
  const [mirrorUrl, setMirrorUrl] = useState("https://mirror.example.com");

  return (
    <div className="space-y-6">
      <div className="border border-gray-200 rounded-lg p-5 space-y-3">
        <div className="flex items-center justify-between">
          <h3 className="text-sm font-semibold">Side-Tags (Isolated Rebuilds & Atomic Merge)</h3>
          <a
            href="/metrics"
            target="_blank"
            rel="noreferrer"
            className="text-xs font-mono text-blue-600 hover:text-blue-700"
          >
            Prometheus /metrics →
          </a>
        </div>
        <div className="flex flex-wrap gap-2">
          <select
            value={baseTag}
            onChange={(e) => setBaseTag(e.target.value)}
            className="border border-gray-200 rounded-md px-3 py-1.5 text-xs font-mono"
          >
            {tags.map((t) => (
              <option key={t.id} value={t.name}>
                {t.name}
              </option>
            ))}
          </select>
          <button
            onClick={async () => {
              await api.createSideTag({ base_tag: baseTag });
              onNotify(`Created side-tag from ${baseTag}`);
              onRefresh();
            }}
            className="px-3 py-1.5 rounded-md bg-blue-600 text-white text-xs font-medium hover:bg-blue-700"
          >
            Create Side-Tag
          </button>
        </div>
        <div className="divide-y divide-gray-200 border border-gray-200 rounded-md">
          {sideTags.length === 0 ? (
            <div className="p-3 text-xs text-gray-500">No side-tags created yet.</div>
          ) : (
            sideTags.map((st) => (
              <div key={st.id} className="p-3 flex items-center justify-between text-xs">
                <div>
                  <span className="font-mono font-medium">{st.name}</span>
                  <span className="ml-2 text-gray-500">
                    base: {st.base_tag} · {st.succeeded_count}/{st.build_count} builds
                  </span>
                </div>
                {st.archived ? (
                  <span className="px-2 py-0.5 rounded bg-gray-100 text-gray-600">merged/archived</span>
                ) : (
                  <button
                    onClick={async () => {
                      await api.mergeSideTag(st.name);
                      onNotify(`Merged ${st.name} into ${st.base_tag}`);
                      onRefresh();
                    }}
                    className="px-2.5 py-1 rounded border border-blue-200 text-blue-700 bg-blue-50 hover:bg-blue-100 font-medium"
                  >
                    Merge into {st.base_tag}
                  </button>
                )}
              </div>
            ))
          )}
        </div>
      </div>

      <div className="grid grid-cols-1 md:grid-cols-2 gap-6">
        <div className="border border-gray-200 rounded-lg p-5 space-y-3">
          <h3 className="text-sm font-semibold">Chain Builds (DAG)</h3>
          {chains.length === 0 ? (
            <div className="text-xs text-gray-500">No DAG chains submitted yet (POST /api/v1/chains).</div>
          ) : (
            chains.map((c) => (
              <div key={c.id} className="border border-gray-200 rounded p-3 text-xs space-y-1">
                <div className="flex justify-between font-medium">
                  <span>{c.name}</span>
                  <span className="font-mono text-blue-600">{c.state}</span>
                </div>
                <div className="font-mono text-[11px] text-gray-500">
                  {c.nodes.map((n) => `${n.key}:${n.state}`).join(" → ")}
                </div>
              </div>
            ))
          )}
        </div>

        <div className="border border-gray-200 rounded-lg p-5 space-y-3">
          <h3 className="text-sm font-semibold">Mass Rebuilds</h3>
          <div className="flex gap-2">
            <input
              value={mrName}
              onChange={(e) => setMrName(e.target.value)}
              className="border border-gray-200 rounded-md px-2.5 py-1 text-xs flex-1"
            />
            <select
              value={mrTarget}
              onChange={(e) => setMrTarget(e.target.value)}
              className="border border-gray-200 rounded-md px-2.5 py-1 text-xs font-mono"
            >
              {targets.map((t) => (
                <option key={t.id} value={t.name}>
                  {t.name}
                </option>
              ))}
            </select>
            <button
              onClick={async () => {
                await api.createMassRebuild({
                  name: mrName,
                  target_name: mrTarget,
                  use_side_tag: true,
                });
                onNotify(`Started mass rebuild ${mrName}`);
                onRefresh();
              }}
              className="px-2.5 py-1 rounded bg-blue-600 text-white text-xs font-medium hover:bg-blue-700"
            >
              Start
            </button>
          </div>
          {massRebuilds.map((m) => (
            <div key={m.id} className="border border-gray-200 rounded p-3 text-xs">
              <div className="flex justify-between font-medium">
                <span>{m.name}</span>
                <span className="font-mono">{m.state}</span>
              </div>
              <div className="font-mono text-[11px] text-gray-500 mt-1">
                {m.succeeded_packages}/{m.total_packages} ok · {m.failed_packages} failed
                {m.side_tag ? ` · side-tag: ${m.side_tag}` : ""}
              </div>
            </div>
          ))}
        </div>
      </div>

      <div className="border border-gray-200 rounded-lg p-5 space-y-3">
        <h3 className="text-sm font-semibold">Multi-Region Mirrors & CDN</h3>
        <div className="grid grid-cols-1 md:grid-cols-4 gap-2">
          <input
            value={mirrorName}
            onChange={(e) => setMirrorName(e.target.value)}
            className="border border-gray-200 rounded-md px-2.5 py-1.5 text-xs"
            placeholder="Mirror name"
          />
          <input
            value={mirrorRegion}
            onChange={(e) => setMirrorRegion(e.target.value)}
            className="border border-gray-200 rounded-md px-2.5 py-1.5 text-xs font-mono"
            placeholder="Region"
          />
          <input
            value={mirrorUrl}
            onChange={(e) => setMirrorUrl(e.target.value)}
            className="border border-gray-200 rounded-md px-2.5 py-1.5 text-xs font-mono"
            placeholder="https://mirror..."
          />
          <button
            onClick={async () => {
              await api.upsertMirror({
                name: mirrorName,
                region: mirrorRegion,
                base_url: mirrorUrl,
                sync_mode: "cdn",
              });
              onNotify(`Saved mirror ${mirrorName}`);
              onRefresh();
            }}
            className="px-3 py-1.5 rounded-md bg-blue-600 text-white text-xs font-medium hover:bg-blue-700"
          >
            Add Mirror
          </button>
        </div>
        <div className="divide-y divide-gray-200 border border-gray-200 rounded-md">
          {mirrors.length === 0 ? (
            <div className="p-3 text-xs text-gray-500">No mirrors configured yet.</div>
          ) : (
            mirrors.map((m) => (
              <div key={m.id} className="p-3 flex items-center justify-between text-xs">
                <div>
                  <span className="font-mono font-medium">{m.name}</span>
                  <span className="ml-2 text-gray-500">
                    [{m.region}] {m.base_url} · {m.last_status}
                  </span>
                </div>
                <button
                  onClick={async () => {
                    await api.syncMirror(m.id);
                    onNotify(`Synced mirror ${m.name}`);
                    onRefresh();
                  }}
                  className="px-2.5 py-1 rounded border border-gray-200 hover:bg-gray-50 font-medium"
                >
                  Sync Now
                </button>
              </div>
            ))
          )}
        </div>
      </div>
    </div>
  );
}
