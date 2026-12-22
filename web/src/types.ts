export type BuildState =
  | "queued"
  | "preparing"
  | "env_building"
  | "building"
  | "signing"
  | "indexing"
  | "succeeded"
  | "failed"
  | "canceled";

export type RepoMutability = "immutable" | "mutable";
export type RepoSyncPolicy = "pinned" | "tracking";
export type InstalledPackageSource = "external" | "internal";

export interface InstalledPackage {
  name: string;
  epoch?: string | null;
  version: string;
  release?: string | null;
  arch?: string | null;
  checksum?: string | null;
  source: InstalledPackageSource;
}

export interface InternalRepoDef {
  tag: string;
  url: string;
  index_digest: string;
  public_key_url?: string | null;
  priority: number;
}

export interface ExternalRepoDigest {
  name: string;
  url: string;
  mutability: RepoMutability;
  sync_policy: RepoSyncPolicy;
  metadata_sha256: string;
  checked_at: string;
}

export interface RepoSnapshotRecord {
  id: string;
  base_snapshot_id: string;
  distro_profile_id: string;
  tag_name: string;
  arch: string;
  external_repos: ExternalRepoDigest[];
  internal_repos: InternalRepoDef[];
  created_at: string;
}

export interface RepoSnapshotsResponse {
  snapshots: RepoSnapshotRecord[];
}

export interface RefreshRepoSnapshotsResponse {
  refreshed: number;
  lazy_base_build: boolean;
  snapshots: RepoSnapshotRecord[];
}

export interface EnvImagePackagesResponse {
  env_key: string;
  layer_kind: "buildroot" | "base";
  distro_profile_id: string;
  arch: string;
  repo_snapshot_id: string | null;
  count: number;
  installed_packages: InstalledPackage[];
}

export interface ImpactedBuildEntry {
  build_id: string;
  package_name: string;
  nvr: string;
  distro_profile_id: string;
  target_name: string;
  state: BuildState;
  env_key: string | null;
  matched_layers: string[];
  matched_packages: InstalledPackage[];
  created_at: string;
}

export interface ImpactedBuildsResponse {
  query: {
    package: string;
    version: string | null;
    release: string | null;
    arch: string | null;
    distro: string | null;
  };
  count: number;
  impacted_builds: ImpactedBuildEntry[];
}

export interface PackageRecord {
  id: string;
  name: string;
  description: string;
  upstream_repo_url: string;
  default_ref: string;
  owner: string;
  source_prep?: Record<string, Record<string, unknown>>;
  created_at: string;
}

export interface TagPackageRecord {
  tag_name: string;
  package_name: string;
  owner: string;
  blocked: boolean;
  added_at: string;
}

export interface RepoPackageEntry {
  filename: string;
  path: string;
  download_url: string;
  arch: string;
  kind: string;
  size_bytes: number | null;
  sha256: string | null;
  signed: boolean | null;
  package_name: string | null;
  nvr: string | null;
  build_id: string | null;
  artifact_download_url: string | null;
  modified_at: string | null;
}

export interface RepoMetadataEntry {
  filename: string;
  path: string;
  download_url: string;
  size_bytes: number | null;
  modified_at: string | null;
}

export interface TagRepoResponse {
  tag: string;
  distro_profile_id: string;
  family: "rpm" | "apk" | "custom" | null;
  repo_url: string;
  mirrorlist_url: string;
  public_base_url?: string | null;
  package_count: number;
  metadata_count: number;
  total_size_bytes: number;
  packages: RepoPackageEntry[];
  metadata_files: RepoMetadataEntry[];
}

export interface TagReposListResponse {
  count: number;
  repos: TagRepoResponse[];
}

export interface PackageDetailResponse {
  package: PackageRecord;
  tag_bindings: TagPackageRecord[];
  builds: BuildRecord[];
}

export interface PackageSummary {
  id: string;
  name: string;
  description: string;
  upstream_repo_url: string;
  default_ref: string;
  owner: string;
  source_prep?: Record<string, Record<string, unknown>>;
  created_at: string;
  allowed_tags: string[];
  build_count: number;
  succeeded_count: number;
  distros: string[];
}

export interface SubmitPrefill {
  targetName?: string;
  packageName?: string;
  nonce: number;
}

export interface OverviewStats {
  version?: string;
  total_builds: number;
  succeeded_builds: number;
  active_builds: number;
  active_tasks?: number;
  cache_hit_rate: number;
  env_image_count: number;
  env_storage_bytes: number;
  online_workers: number;
  distro_count: number;
  package_count?: number;
}

export interface BuildManifest {
  schema_version: number;
  distro_profile_id: string;
  arch: string;
  buildroot_mode: "repo-scratch" | "base-image";
  base_env_key: string;
  env_key: string;
  env_image_ref: string;
  env_image_digest: string | null;
  base_image_size_bytes?: number | null;
  env_image_size_bytes?: number | null;
  env_cache_hit: boolean;
  base_cache_hit: boolean;
  base_repo_snapshot_id?: string;
  repo_snapshot_id: string;
  internal_repos?: InternalRepoDef[];
  source_uri: string;
  source_ref: string;
  source_commit: string | null;
  source_sha256: string | null;
  resolved_build_deps: string[];
  base_installed_packages?: InstalledPackage[];
  installed_packages?: InstalledPackage[];
  network_isolated: boolean;
  compile_cache_mode?: "strict" | "fast";
  built_at: string;
}

export interface BuildArtifactDto {
  filename: string;
  arch: string;
  kind?: string;
  size_bytes: number;
  sha256: string;
  signed: boolean;
  download_url: string;
}

export interface BuildRecord {
  id: string;
  package_id?: string | null;
  target_name: string;
  distro_profile_id: string;
  package_name: string;
  nvr: string;
  is_scratch: boolean;
  source_type: "git" | "upload" | "webhook" | "rebuild";
  source_uri: string;
  source_ref: string;
  source_commit: string | null;
  arches: string[];
  tags: string[];
  state: BuildState;
  env_key: string | null;
  env_cache_hit: boolean | null;
  base_cache_hit: boolean | null;
  error_summary: string | null;
  manifest: BuildManifest | null;
  artifacts: BuildArtifactDto[];
  repo_index_sha256: string | null;
  base_dockerfile: string | null;
  buildroot_dockerfile: string | null;
  compile_cache_mode?: "strict" | "fast";
  created_by: string;
  created_at: string;
  finished_at: string | null;
}

export interface LogEntry {
  id: number;
  stage: string;
  stream: string;
  line: string;
  timestamp: string;
}

export interface DistroRepositoryDef {
  name: string;
  url_template: string;
  enabled: boolean;
  mutability?: RepoMutability;
  sync_policy?: RepoSyncPolicy | null;
}

export interface DistroProfileDto {
  id: string;
  raw_yaml: string;
  version: string;
  family: "rpm" | "apk" | "custom";
  display_name: string;
  arches: string[];
  buildroot: {
    mode: "repo-scratch" | "base-image";
    bootstrap_image: string | null;
    base_packages: string[];
  };
  repositories: DistroRepositoryDef[];
}

export interface TagRecord {
  id: string;
  name: string;
  distro_profile_id: string;
  parent_tags: string[];
  locked: boolean;
  description: string;
  is_side_tag?: boolean;
  base_tag?: string | null;
  archived?: boolean;
}

export interface TargetRecord {
  id: string;
  name: string;
  distro_profile_id: string;
  build_tag: string;
  dest_tag: string;
  enabled_arches: string[];
}

export interface EnvImageRecord {
  env_key: string;
  layer_kind: "buildroot" | "base";
  parent_env_key: string | null;
  distro_profile_id: string;
  arch: string;
  buildroot_mode: "repo-scratch" | "base-image";
  repo_snapshot_id: string | null;
  oci_ref: string;
  oci_digest?: string | null;
  deps: string[];
  installed_packages?: InstalledPackage[];
  size_bytes: number;
  hit_count: number;
  pinned: boolean;
  last_used_at: string;
  created_at?: string;
}

export type Role = "admin" | "maintainer" | "builder" | "viewer";

export interface Principal {
  subject: string;
  display_name: string;
  roles: Role[];
  provider: string;
}

export interface AuthStatus {
  auth_required: boolean;
  methods: string[];
  principal: Principal | null;
  session_ttl_secs: number;
}

export interface ApiTokenRecord {
  id: string;
  name: string;
  owner: string;
  token_prefix: string;
  roles: Role[];
  created_at: string;
  is_bootstrap?: boolean;
}

export interface CreatedApiTokenResponse {
  id: string;
  name: string;
  token_prefix: string;
  roles: Role[];
  token: string;
}

export interface WorkerRecord {
  id: string;
  name: string;
  arch: string;
  runtime_kind: string;
  concurrency: number;
  active_tasks: number;
  status: string;
  last_heartbeat_at: string;
}

export interface PublicKeyMeta {
  id: string;
  name: string;
  algo: string;
  fingerprint: string;
  public_key_pem: string;
  key_ref: string;
}

export interface WebhookRecord {
  id: string;
  name: string;
  provider: string;
  repo_url: string;
  package_name?: string | null;
  api_base_url?: string | null;
  branch_pattern: string;
  target_name: string;
  has_status_token: boolean;
  scratch_on_pr: boolean;
  scratch_on_push: boolean;
  enabled: boolean;
  callback_path: string;
  created_at: string;
}

export interface AuditLogEntry {
  id: number;
  actor: string;
  action: string;
  resource_type: string;
  resource_id: string;
  created_at: string;
}

export interface SideTagSummary {
  id: string;
  name: string;
  distro_profile_id: string;
  base_tag: string | null;
  locked: boolean;
  archived: boolean;
  merged_at: string | null;
  description: string;
  build_count: number;
  succeeded_count: number;
}

export interface ChainNodeRecord {
  key: string;
  package_name: string;
  nvr: string;
  depends_on: string[];
  build_id: string | null;
  state: string;
}

export interface ChainBuildRecord {
  id: string;
  name: string;
  target_name: string;
  state: string;
  nodes: ChainNodeRecord[];
  created_by: string;
  created_at: string;
}

export interface MassRebuildRecord {
  id: string;
  name: string;
  target_name: string;
  side_tag: string | null;
  state: string;
  total_packages: number;
  succeeded_packages: number;
  failed_packages: number;
  waves: { wave_index: number; packages: string[]; state: string }[];
  created_at: string;
}

export interface MirrorRecord {
  id: string;
  name: string;
  region: string;
  base_url: string;
  sync_mode: string;
  enabled: boolean;
  last_synced_at: string | null;
  last_status: string;
}

export interface ReproReport {
  id: string;
  build_id: string;
  rebuild_id: string | null;
  reproducible: boolean;
  summary: string;
  artifact_diffs: {
    filename: string;
    arch: string;
    matched: boolean;
    diff_summary: string;
  }[];
  diffoscope_output: string | null;
  created_at: string;
}

export interface BuildDiagnostics {
  build_id: string;
  state: BuildState;
  error_summary: string | null;
  failure_log_tail: string[];
  detected_issues: string[];
  last_good_build_id: string | null;
  last_good_nvr: string | null;
  deps_added: string[];
  deps_removed: string[];
}

export type TaskState = "queued" | "leased" | "running" | "succeeded" | "failed" | "canceled";

export interface TaskRecord {
  id: string;
  build_id: string | null;
  parent_task_id: string | null;
  kind: string;
  method: string;
  owner: string;
  label: string;
  stage: string | null;
  arch: string;
  state: TaskState;
  worker_id: string | null;
  worker_name: string | null;
  lease_expires_at: string | null;
  build_nvr: string | null;
  package_name: string | null;
  target_name: string | null;
  distro_profile_id: string | null;
  child_count: number;
  duration_ms: number | null;
  error_message: string | null;
  payload_json: Record<string, unknown>;
  result_json: Record<string, unknown>;
  created_at: string;
  started_at: string | null;
  finished_at: string | null;
}

export interface TaskCounts {
  active: number;
  running: number;
  leased: number;
  queued: number;
  failed: number;
  succeeded: number;
  canceled: number;
  all: number;
}

export interface TasksResponse {
  tasks: TaskRecord[];
  total: number;
  counts: TaskCounts;
}

export interface TaskDetailResponse {
  task: TaskRecord;
  parent: TaskRecord | null;
  children: TaskRecord[];
  logs: LogEntry[];
}
