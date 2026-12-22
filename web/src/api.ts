import type {
  ApiTokenRecord,
  AuditLogEntry,
  AuthStatus,
  BuildDiagnostics,
  BuildRecord,
  ChainBuildRecord,
  CreatedApiTokenResponse,
  DistroProfileDto,
  EnvImagePackagesResponse,
  EnvImageRecord,
  ImpactedBuildsResponse,
  InstalledPackage,
  LogEntry,
  MassRebuildRecord,
  MirrorRecord,
  OverviewStats,
  PackageDetailResponse,
  PackageSummary,
  Principal,
  PublicKeyMeta,
  RefreshRepoSnapshotsResponse,
  RepoSnapshotsResponse,
  ReproReport,
  Role,
  SideTagSummary,
  TagPackageRecord,
  TagRecord,
  TagRepoResponse,
  TagReposListResponse,
  TargetRecord,
  TaskDetailResponse,
  TasksResponse,
  WebhookRecord,
  WorkerRecord,
} from "./types";

export class ApiError extends Error {
  status: number;
  constructor(status: number, message: string) {
    super(message);
    this.name = "ApiError";
    this.status = status;
  }
}

let unauthorizedHandler: (() => void) | null = null;

export function setUnauthorizedHandler(handler: (() => void) | null) {
  unauthorizedHandler = handler;
}

async function req<T>(
  path: string,
  init?: RequestInit & { suppressUnauthorizedHandler?: boolean }
): Promise<T> {
  const { suppressUnauthorizedHandler, headers, ...rest } = init ?? {};
  const res = await fetch(path, {
    credentials: "same-origin",
    headers: {
      ...(rest.body instanceof FormData ? {} : { "Content-Type": "application/json" }),
      ...(headers ?? {}),
    },
    ...rest,
  });
  if (!res.ok) {
    let msg = `HTTP ${res.status}`;
    try {
      const data = await res.json();
      if (data.error) msg = data.error;
    } catch {
      // ignore non-json error
    }
    if (res.status === 401 && !suppressUnauthorizedHandler && unauthorizedHandler) {
      unauthorizedHandler();
    }
    throw new ApiError(res.status, msg);
  }
  if (res.status === 204) {
    return undefined as T;
  }
  return res.json() as Promise<T>;
}

function buildQuery(params: Record<string, string | undefined | null>): string {
  const sp = new URLSearchParams();
  for (const [key, val] of Object.entries(params)) {
    if (val && val.trim()) {
      sp.set(key, val.trim());
    }
  }
  const s = sp.toString();
  return s ? `?${s}` : "";
}

export const api = {
  authStatus: () =>
    req<AuthStatus>("/api/v1/auth/status", { suppressUnauthorizedHandler: true }),
  authLogin: (token: string) =>
    req<{ principal: Principal; expires_at: string }>("/api/v1/auth/login", {
      method: "POST",
      body: JSON.stringify({ token }),
      suppressUnauthorizedHandler: true,
    }),
  authLogout: () =>
    req<{ logged_out: boolean }>("/api/v1/auth/logout", {
      method: "POST",
      suppressUnauthorizedHandler: true,
    }),
  authTokens: () => req<ApiTokenRecord[]>("/api/v1/auth/tokens"),
  createAuthToken: (body: { name: string; roles: Role[] }) =>
    req<CreatedApiTokenResponse>("/api/v1/auth/tokens", {
      method: "POST",
      body: JSON.stringify(body),
    }),
  deleteAuthToken: (id: string) =>
    req<void>(`/api/v1/auth/tokens/${encodeURIComponent(id)}`, { method: "DELETE" }),
  overview: () => req<OverviewStats>("/api/v1/overview"),
  packages: () => req<PackageSummary[]>("/api/v1/packages"),
  packageDetail: (name: string) =>
    req<PackageDetailResponse>(`/api/v1/packages/${encodeURIComponent(name)}`),
  createPackage: (body: {
    name: string;
    description: string;
    upstream_repo_url: string;
    default_ref: string;
    owner: string;
  }) => req<PackageSummary>("/api/v1/packages", { method: "POST", body: JSON.stringify(body) }),
  impactedBuilds: (
    pkgName: string,
    filters?: { version?: string; release?: string; arch?: string; distro?: string }
  ) =>
    req<ImpactedBuildsResponse>(
      `/api/v1/packages/${encodeURIComponent(pkgName.trim())}/impacted-builds${buildQuery({
        version: filters?.version,
        release: filters?.release,
        arch: filters?.arch,
        distro: filters?.distro,
      })}`
    ),
  tagPackages: (tag: string) =>
    req<TagPackageRecord[]>(`/api/v1/tags/${encodeURIComponent(tag)}/packages`),
  tagRepo: (
    tag: string,
    filters?: { arch?: string; kind?: string; package?: string; search?: string }
  ) =>
    req<TagRepoResponse>(
      `/api/v1/tags/${encodeURIComponent(tag)}/repo${buildQuery({
        arch: filters?.arch,
        kind: filters?.kind,
        package: filters?.package,
        search: filters?.search,
      })}`
    ),
  tagRepos: (filters?: {
    distro?: string;
    tag?: string;
    arch?: string;
    kind?: string;
    package?: string;
    search?: string;
    include_archived?: boolean;
  }) =>
    req<TagReposListResponse>(
      `/api/v1/repos${buildQuery({
        distro: filters?.distro,
        tag: filters?.tag,
        arch: filters?.arch,
        kind: filters?.kind,
        package: filters?.package,
        search: filters?.search,
        include_archived: filters?.include_archived ? "true" : undefined,
      })}`
    ),
  addTagPackage: (tag: string, body: { package_name: string; owner: string; blocked: boolean }) =>
    req(`/api/v1/tags/${encodeURIComponent(tag)}/packages`, {
      method: "POST",
      body: JSON.stringify(body),
    }),
  builds: (params?: string) => req<BuildRecord[]>(`/api/v1/builds${params ? `?${params}` : ""}`),
  build: (id: string) => req<BuildRecord>(`/api/v1/builds/${encodeURIComponent(id)}`),
  buildLogs: (id: string) => req<LogEntry[]>(`/api/v1/builds/${encodeURIComponent(id)}/logs`),
  submitBuild: (body: {
    target_name: string;
    package_name: string;
    nvr: string;
    source_uri: string;
    source_ref: string;
    arches: string[];
    build_deps: string[];
    is_scratch: boolean;
    compile_cache_mode?: "strict" | "fast";
  }) => req<BuildRecord>("/api/v1/builds", { method: "POST", body: JSON.stringify(body) }),
  uploadBuild: (form: FormData) =>
    req<BuildRecord>("/api/v1/builds/upload", { method: "POST", body: form }),
  rebuild: (id: string) =>
    req<BuildRecord>(`/api/v1/builds/${encodeURIComponent(id)}/rebuild`, { method: "POST" }),
  cancel: (id: string) =>
    req<BuildRecord>(`/api/v1/builds/${encodeURIComponent(id)}/cancel`, { method: "POST" }),
  promote: (tag: string, build_id: string) =>
    req<BuildRecord>(`/api/v1/tags/${encodeURIComponent(tag)}/promote`, {
      method: "POST",
      body: JSON.stringify({ build_id }),
    }),
  profiles: () => req<DistroProfileDto[]>("/api/v1/distros/profiles"),
  importProfile: (yaml: string) =>
    req<DistroProfileDto>("/api/v1/distros/profiles", {
      method: "POST",
      body: JSON.stringify({ yaml }),
    }),
  tags: () => req<TagRecord[]>("/api/v1/tags"),
  createTag: (body: {
    name: string;
    distro_profile_id: string;
    parent_tags: string[];
    locked?: boolean;
    description: string;
  }) => req<TagRecord>("/api/v1/tags", { method: "POST", body: JSON.stringify(body) }),
  targets: () => req<TargetRecord[]>("/api/v1/targets"),
  createTarget: (body: {
    name: string;
    distro_profile_id: string;
    build_tag: string;
    dest_tag: string;
    enabled_arches: string[];
  }) => req<TargetRecord>("/api/v1/targets", { method: "POST", body: JSON.stringify(body) }),
  repoSnapshots: (filters?: { distro?: string; arch?: string; tag?: string }) =>
    req<RepoSnapshotsResponse>(
      `/api/v1/repo-snapshots${buildQuery({
        distro: filters?.distro,
        arch: filters?.arch,
        tag: filters?.tag,
      })}`
    ),
  refreshRepoSnapshots: (body?: {
    distro_profile_id?: string | null;
    tag_name?: string | null;
    arch?: string | null;
    force_pinned?: boolean;
  }) =>
    req<RefreshRepoSnapshotsResponse>("/api/v1/repo-snapshots/refresh", {
      method: "POST",
      body: JSON.stringify(body ?? {}),
    }),
  envImages: () => req<EnvImageRecord[]>("/api/v1/env-images"),
  envImagePackages: (envKey: string) =>
    req<EnvImagePackagesResponse>(`/api/v1/env-images/${encodeURIComponent(envKey)}/packages`),
  pinEnv: (key: string, pinned: boolean) =>
    req<EnvImageRecord>(`/api/v1/env-images/${encodeURIComponent(key)}/pin`, {
      method: "POST",
      body: JSON.stringify({ pinned }),
    }),
  gcEnv: (dry_run: boolean) =>
    req<{ dry_run: boolean; reclaimable_count: number; reclaimable_bytes?: number; keys: string[] }>(
      "/api/v1/env-images/gc",
      {
        method: "POST",
        body: JSON.stringify({ dry_run }),
      }
    ),
  warmEnv: (body?: { distro_profile_id?: string | null; arch?: string | null }) =>
    req<{ warmed: unknown[] }>("/api/v1/env-images/warm", {
      method: "POST",
      body: JSON.stringify(body ?? {}),
    }),
  diagnostics: (id: string) =>
    req<BuildDiagnostics>(`/api/v1/builds/${encodeURIComponent(id)}/diagnostics`),
  reproReports: (id: string) =>
    req<ReproReport[]>(`/api/v1/builds/${encodeURIComponent(id)}/reproducibility`),
  verifyRepro: (id: string) =>
    req<{ status: string; rebuild_id?: string }>(
      `/api/v1/builds/${encodeURIComponent(id)}/verify-repro`,
      {
        method: "POST",
        body: JSON.stringify({}),
      }
    ),
  sideTags: () => req<SideTagSummary[]>("/api/v1/side-tags"),
  createSideTag: (body: { base_tag: string; name?: string }) =>
    req("/api/v1/side-tags", { method: "POST", body: JSON.stringify(body) }),
  mergeSideTag: (name: string) =>
    req(`/api/v1/side-tags/${encodeURIComponent(name)}/merge`, { method: "POST" }),
  chains: () => req<ChainBuildRecord[]>("/api/v1/chains"),
  massRebuilds: () => req<MassRebuildRecord[]>("/api/v1/mass-rebuilds"),
  createMassRebuild: (body: { name: string; target_name: string; use_side_tag: boolean }) =>
    req<MassRebuildRecord>("/api/v1/mass-rebuilds", {
      method: "POST",
      body: JSON.stringify(body),
    }),
  mirrors: () => req<MirrorRecord[]>("/api/v1/mirrors"),
  upsertMirror: (body: { name: string; region: string; base_url: string; sync_mode: string }) =>
    req<MirrorRecord>("/api/v1/mirrors", { method: "POST", body: JSON.stringify(body) }),
  syncMirror: (id: string) =>
    req<MirrorRecord>(`/api/v1/mirrors/${encodeURIComponent(id)}/sync`, { method: "POST" }),
  keys: () => req<PublicKeyMeta[]>("/api/v1/keys"),
  workers: () => req<WorkerRecord[]>("/api/v1/workers"),
  deleteWorker: (id: string) =>
    req<void>(`/api/v1/workers/${encodeURIComponent(id)}`, { method: "DELETE" }),
  webhooks: () => req<WebhookRecord[]>("/api/v1/webhooks"),
  createWebhook: (body: {
    name: string;
    provider: string;
    repo_url: string;
    package_name?: string | null;
    api_base_url?: string | null;
    branch_pattern: string;
    target_name: string;
    secret: string;
    status_token?: string | null;
    scratch_on_pr: boolean;
    scratch_on_push: boolean;
    enabled?: boolean;
  }) => req<WebhookRecord>("/api/v1/webhooks", { method: "POST", body: JSON.stringify(body) }),
  updateWebhook: (
    id: string,
    body: {
      name?: string;
      provider?: string;
      repo_url?: string;
      package_name?: string;
      api_base_url?: string;
      branch_pattern?: string;
      target_name?: string;
      secret?: string;
      status_token?: string;
      clear_status_token?: boolean;
      scratch_on_pr?: boolean;
      scratch_on_push?: boolean;
      enabled?: boolean;
    }
  ) =>
    req<WebhookRecord>(`/api/v1/webhooks/${encodeURIComponent(id)}`, {
      method: "PATCH",
      body: JSON.stringify(body),
    }),
  deleteWebhook: (id: string) =>
    req<void>(`/api/v1/webhooks/${encodeURIComponent(id)}`, { method: "DELETE" }),
  audit: () => req<AuditLogEntry[]>("/api/v1/audit"),
  tasks: (filters?: {
    state?: string;
    kind?: string;
    method?: string;
    arch?: string;
    owner?: string;
    worker?: string;
    build_id?: string;
    q?: string;
    limit?: number;
  }) =>
    req<TasksResponse>(
      `/api/v1/tasks${buildQuery({
        state: filters?.state,
        kind: filters?.kind,
        method: filters?.method,
        arch: filters?.arch,
        owner: filters?.owner,
        worker: filters?.worker,
        build_id: filters?.build_id,
        q: filters?.q,
        limit: filters?.limit ? String(filters.limit) : undefined,
      })}`
    ),
  task: (id: string) => req<TaskDetailResponse>(`/api/v1/tasks/${encodeURIComponent(id)}`),
  taskLogs: (id: string) => req<LogEntry[]>(`/api/v1/tasks/${encodeURIComponent(id)}/logs`),
  cancelTask: (id: string) =>
    req<{ task: unknown }>(`/api/v1/tasks/${encodeURIComponent(id)}/cancel`, {
      method: "POST",
    }),
};

export function toAbsoluteUrl(pathOrUrl: string): string {
  if (/^https?:\/\//i.test(pathOrUrl)) return pathOrUrl;
  const origin = typeof window !== "undefined" ? window.location.origin : "";
  if (!origin) return pathOrUrl;
  return pathOrUrl.startsWith("/") ? `${origin}${pathOrUrl}` : `${origin}/${pathOrUrl}`;
}

export function buildTagRepoPath(distro: string, tag: string): string {
  return `/repo/${encodeURIComponent(distro)}/${encodeURIComponent(tag)}/`;
}

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const kb = bytes / 1024;
  if (kb < 1024) return `${kb.toFixed(1)} KB`;
  const mb = kb / 1024;
  if (mb < 1024) return `${mb.toFixed(1)} MB`;
  return `${(mb / 1024).toFixed(2)} GB`;
}

export function formatPackageVersion(pkg: InstalledPackage): string {
  let out = "";
  if (pkg.epoch && pkg.epoch !== "0") {
    out += `${pkg.epoch}:`;
  }
  out += pkg.version;
  if (pkg.release) {
    out += `-${pkg.release}`;
  }
  return out;
}

export function formatPackageFull(pkg: InstalledPackage): string {
  const base = `${pkg.name}-${formatPackageVersion(pkg)}`;
  return pkg.arch ? `${base}.${pkg.arch}` : base;
}

export function formatShortHash(hash: string | null | undefined, head = 16): string {
  if (!hash) return "—";
  if (hash.length <= head + 4) return hash;
  return `${hash.slice(0, head)}…`;
}

export function formatTimestamp(ts: string | null | undefined): string {
  if (!ts) return "—";
  const d = new Date(ts);
  if (Number.isNaN(d.getTime())) return ts;
  return d.toLocaleString();
}

export function formatDuration(ms: number | null | undefined): string {
  if (ms === null || ms === undefined || Number.isNaN(ms) || ms < 0) return "—";
  if (ms < 1000) return `${Math.round(ms)}ms`;
  const totalSecs = Math.floor(ms / 1000);
  if (totalSecs < 60) return `${totalSecs}s`;
  const mins = Math.floor(totalSecs / 60);
  const secs = totalSecs % 60;
  if (mins < 60) return `${mins}m ${secs}s`;
  const hours = Math.floor(mins / 60);
  const remMins = mins % 60;
  return `${hours}h ${remMins}m`;
}
