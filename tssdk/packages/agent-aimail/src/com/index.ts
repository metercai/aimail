/**
 * @aimail/mail-core — AIMail shared TS core (framework-agnostic).
 *
 * Zero Cordis/dsh dependencies. Future TS agents (e.g. OpenClaw migration)
 * can import this package directly without touching dsh adapter packages.
 */
export * from './types.js'
export * from '../tools/typebox-params.js'
export * from './contract.js'
export { GatewayClient } from './gateway.js'
export type { GatewayClientOptions, GatewayFetchImpl } from './gateway.js'
export { startSystemPull, type SystemPullHandle } from './system-pull.js'
export { parseStep } from '../com/native.js'
export type { KernelDelivery, KernelStep } from '../com/native.js'
export {
  AIMAIL_HOME,
  systemsRoot,
  systemDir,
  gatewayConfigPath,
  cleanAddr,
  systemIdForEmail,
  agentConfigPath,
  loadAgentConfig,
  loadConfigBySessionId,
  loadConfigByAgentId,
  loadConfigByEmail,
  saveAgentConfig,
  updateAgentConfig,
} from './config.js'
export {
  ATTESTATION_TRUST_ROOT_ENV,
  cleanAttestationTrustRoot,
  attestationTrustRootForConfig,
  attestationTrustRootForClient,
  syncAttestationTrustRootForNative,
} from './attestation.js'
export {
  isValidSystemId,
  isValidClientId,
  isValidEmail,
  assertValidSystemId,
  assertValidClientId,
  assertValidEmail,
  assertPathWithin,
} from './identifiers.js'
export * from './release-resources.js'
export { listSystemDirs, readSystemConfig } from './system-config.js'
export {
  BINDING_SOURCE_ACTIVATION,
  REQUIRED_BINDING_FIELDS,
  bindingProvenance,
  bindingVerdict,
  refuseBindingAfterGatewayRejection,
  isRefusedByGateway,
  resetGatewayRejections,
  type BindingRefusalVerdict,
  type BindingVerdict,
  type ProvenanceVerdict,
} from './binding-provenance.js'
export { listAgentConfigs } from './config.js'
export {
  activateAddressCodePersist,
  aimailAddress,
  setProfileDirResolver,
  findBindingByEmail,
  setBindingPaused,
  clearPointerIfEmailMatch,
  BINDING_ARCHIVED_SUFFIX,
  archiveLocalBinding,
  PullAuthError,
  AUTH_FATAL_STREAK,
} from './address-code.js'
export {
  AGENT_SYSTEM_STREAM_PATH,
  AGENT_SYSTEM_PENDING_PATH,
  AGENT_SYSTEM_ACK_PATH,
  PULL_HOLD_MAX_MS,
  PULL_HTTP_TIMEOUT_MS,
  PULL_STREAM_READ_TIMEOUT_MS,
  PULL_STREAM_PING_TIMEOUT_MS,
  PULL_REPROBE_INTERVAL_MS,
  PULL_MODE_ENV,
  parsePullMode,
  pullStreamBackoffSecs,
  pullPollBackoffSecs,
  pullDecideNextMode,
} from './pull-contract.js'
export type { PullMode, StreamRoundResult } from './pull-contract.js'
export { isAuthResult } from './pull-contract.js'
export type { PullDeliveryResult } from './address-code.js'
export {
  AGENT_TOOL_NAMES,
  agentTools,
  installAgentSkill,
  startAgentLevel,
} from '../tools/agent-level.js'
export {
  ALL_AGENT_TOOL_NAMES,
  MAIL_TOOL_NAMES,
  MAIL_BOARD_NAMES,
  MAIL_ADMIN_NAMES,
} from '../tools/agent-tools.js'
export type {
  AgentLevelOptions,
  AgentLevelRuntime,
  InstallAgentSkillResult,
} from '../tools/agent-level.js'
export {
  AGENT_SCOPE_SYSTEM_PREFIX,
  DEFAULT_PULL_INTERVAL_MS,
  DEFAULT_PULL_LIMIT,
  isAgentScopeBinding,
  isV1AgentScopeBinding,
  isV2AgentScopeBinding,
  resolveAgentPullSettings,
  startAgentPull,
  buildAgentSystemClient,
  freshDeliveryTarget,
  deliverySkipCheck,
  countActiveAgentSystemBindings,
} from './poll-entry.js'
export type {
  AgentPullHandle,
  AgentPullOverrides,
  AgentPullSettings,
  PullDecisionReason,
  PulledMail,
  PullInboundDelivery,
  StartAgentPullEntriesOptions,
} from './poll-entry.js'
export {
  configureGroups,
  driveGroup,
  ensureGroup,
  pullGroupKey,
  resetPullSupervisorForTests,
  statsGroup,
  stopGroup,
} from './pull-supervisor.js'
export type {
  DriveGroupOptions,
  PullConfigureReport,
  PullGroupHandle,
  PullGroupSpec,
  PullGroupStats,
} from './pull-supervisor.js'
export type {
  RequestClient,
  ActivateAddressCodeResult,
  ActivateAddressCodePersistOptions,
  ActivateAddressCodePersistResult,
  AimailAddressArgs,
  AimailAddressResult,
  BindingLocate,
  LifecycleResult,
  PullBatch,
  PullDelivery,
  PollStats,
  StartPollingOptions,
} from './address-code.js'
export type { SystemGatewayConfig } from './system-config.js'
export {
  setAgentIdentity,
  setAgentModel,
  sendMail,
  manageContacts,
  contactProfile,
  setContactProfile,
  emailSummary,
  setEmailSummary,
  searchMail,
  aimailAddressTool,
} from '../tools/tools.js'
export type { ToolCtx, ToolResult, SendMailArgs, ManageContactsArgs, ContactProfileArgs, EmailSummaryArgs, SearchMailArgs, AimailAddressToolArgs } from '../tools/tools.js'
export {
  indexSnapshotRecord,
  collectAttachmentsMd,
  searchLocalMail,
} from './search.js'
export {
  sanitizeMessageId,
  agentMailDir,
  localMetaPath,
  threadPath,
  saveLocalMeta,
  readLocalMeta,
  stampSessionMeta,
  resolveThreadId,
  saveOutboundSnapshot,
  saveInboundSnapshot,
} from './meta.js'
export type { LocalMeta } from './meta.js'
export {
  registerBoardGateway,
  boardGatewayUrl,
  deriveBoardIdFromAddress,
  normalizeBoardHandle,
  boardStatus,
  boardTaskList,
  boardTaskShow,
  boardHeartbeat,
  boardMembers,
  boardRoles,
} from '../tools/board.js'
export type { BoardStatusArgs, BoardTaskListArgs, BoardTaskShowArgs, BoardHeartbeatArgs, BoardMembersArgs, BoardRolesArgs } from '../tools/board.js'
export { MAIL_TOOLS, MAIL_BOARD, MAIL_ADMIN, AGENT_TOOL_DEFS } from '../tools/tool-registry.js'
export type { MailToolDef, MailToolParam } from '../tools/tool-registry.js'
export {
  PING_PREFIX,
  PONG_PREFIX,
  logPingEvent,
  logAimailInbound,
  parseAimailPersona,
  baseEmail,
  fillTemplate,
  routeAddressFromHeaders,
  promptRuleNameOk,
  readPromptRules,
  promptRuleMatches,
  setSoulProvider,
  setSkillsProvider,
  setToolsetProvider,
} from './preprocess.js'
export { ensureSkillToolExposure } from './skill-exposure.js'
export { listSkillNames, combineSkillNames } from './skill-roots.js'
export { logAimailDispatch } from './log.js'

/** Hot-add seam: fired after a binding is persisted (activation). */
export { onBindingCreated, fireBindingCreated, onBindingRemoved, fireBindingRemoved, type BindingCreatedHook, type BindingRemovedHook } from './binding-hooks.js'

export { packageResourcesRoot } from './resources-root.js'

export {
  getHostDid,
  getHostId,
  getHostIdentity,
  initializeHostIdentity,
  openHostIdentity,
  currentHostHome,
  setAgentHomeResolver,
  setHostIdentityForTests,
  resetHostIdentityForTests,
} from './host-identity.js'
export { leaveClientMember } from './client-control.js'
