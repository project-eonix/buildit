import type {
  AuditLogEntry,
  BuildDiagnostics,
  BuildRecord,
  ChainBuildRecord,
  DistroProfileDto,
  EnvImageRecord,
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

async function req<T>(path: string, init?: RequestInit): Promise<T> {
  const res = await fetch(path, {
    headers: {
      ...(init?.body instanceof FormData ? {} : { "Content-Type": "application/json" }),
      ...(init?.headers ?? {}),
    },
    ...init,
  });
  if (!res.ok) {
    let msg = `HTTP ${res.status}`;
    try {
      const data = await res.json();
      if (data.error) msg = data.error;
    } catch {
      // ignore non-json error
    }
    throw new Error(msg);
  }
  return res.json() as Promise<T>;
}

export const api = {
  overview: () => req<OverviewStats>("/api/v1/overview"),
  packages: () => req<PackageSummary[]>("/api/v1/packages"),
  createPackage: (body: {
    name: string;
    description: string;
    upstream_repo_url: string;
    default_ref: string;
    owner: string;
  }) => req<PackageSummary>("/api/v1/packages", { method: "POST", body: JSON.stringify(body) }),
  addTagPackage: (tag: string, body: { package_name: string; owner: string; blocked: boolean }) =>
    req(`/api/v1/tags/${encodeURIComponent(tag)}/packages`, {
      method: "POST",
      body: JSON.stringify(body),
    }),
  builds: (params?: string) => req<BuildRecord[]>(`/api/v1/builds${params ? `?${params}` : ""}`),
  build: (id: string) => req<BuildRecord>(`/api/v1/builds/${id}`),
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
  rebuild: (id: string) => req<BuildRecord>(`/api/v1/builds/${id}/rebuild`, { method: "POST" }),
  cancel: (id: string) => req<BuildRecord>(`/api/v1/builds/${id}/cancel`, { method: "POST" }),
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
  targets: () => req<TargetRecord[]>("/api/v1/targets"),
  envImages: () => req<EnvImageRecord[]>("/api/v1/env-images"),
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
  warmEnv: () =>
    req<{ warmed: unknown[] }>("/api/v1/env-images/warm", {
      method: "POST",
      body: JSON.stringify({}),
    }),
  diagnostics: (id: string) => req<BuildDiagnostics>(`/api/v1/builds/${id}/diagnostics`),
  reproReports: (id: string) => req<ReproReport[]>(`/api/v1/builds/${id}/reproducibility`),
  verifyRepro: (id: string) =>
    req<{ status: string; rebuild_id?: string }>(`/api/v1/builds/${id}/verify-repro`, {
      method: "POST",
      body: JSON.stringify({}),
    }),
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
    req<MirrorRecord>(`/api/v1/mirrors/${id}/sync`, { method: "POST" }),
  keys: () => req<PublicKeyMeta[]>("/api/v1/keys"),
  workers: () => req<WorkerRecord[]>("/api/v1/workers"),
  webhooks: () => req<WebhookRecord[]>("/api/v1/webhooks"),
  createWebhook: (body: {
    name: string;
    provider: string;
    repo_url: string;
    branch_pattern: string;
    target_name: string;
    secret: string;
    scratch_on_pr: boolean;
  }) => req<WebhookRecord>("/api/v1/webhooks", { method: "POST", body: JSON.stringify(body) }),
  audit: () => req<AuditLogEntry[]>("/api/v1/audit"),
};

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const kb = bytes / 1024;
  if (kb < 1024) return `${kb.toFixed(1)} KB`;
  const mb = kb / 1024;
  if (mb < 1024) return `${mb.toFixed(1)} MB`;
  return `${(mb / 1024).toFixed(2)} GB`;
}
