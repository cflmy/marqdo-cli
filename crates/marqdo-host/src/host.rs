//! CapabilityHost: the only entry point for side effects.
//!
//! The runtime never touches files, processes or the math kernel directly; it
//! calls [`Host::invoke`]. Authorization is checked here, at the point of
//! execution, not at parse/compile time.

use std::collections::{BTreeMap, BTreeSet};
use std::net::{TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::plugin::{
    CapabilityHandler, HostTarget, LoadOptions, LoadedPlugin, PluginKind, PluginManifest,
};
use marqdo_host_contract::{
    DocumentModule, ExecutionContext, FrameId, Host, HostOp, ResourceRead, RuntimeObservation,
};
use marqdo_plugin_abi::{ErrorKind as PluginErrorKind, PluginError};
use marqdo_span::Span;
use marqdo_value::{ErrorCategory, ResourceHandle, RuntimeError, Value};
use rustls::pki_types::CertificateDer;

use crate::budget::Budget;
use crate::capability::{Capabilities, CapabilityAudit, CapabilityBroker};
use crate::fs::ProjectFs;
use crate::handles::{contains_plugin_handle, PluginHandleTable};
use crate::observe::{
    encode_value, estimate_event_bytes, ObservationConfig, ObservationError, ObservationEvent,
    ObservationSink, ObservationState,
};
use crate::plugin_worker::WorkerPlugin;
use crate::provider_c::{load_package, CResourceProvider};
use crate::provider_worker::WorkerResourceProvider;
use crate::resource::{
    is_core_resource_kind, ResourceProvider, ResourceTable, SharedResourceProvider,
};
use marqdo_sandbox::{PlatformCapabilities, SandboxMode};

mod dispatch;
mod providers;
mod resource_ops;
mod resource_requests;

/// Default capability host implementation.
pub struct StdHost {
    /// Requested sandbox mode.
    pub mode: SandboxMode,
    /// Platform capability report.
    pub platform: PlatformCapabilities,
    /// Effective grants.
    pub capabilities: Capabilities,
    /// Bounded resources.
    pub budget: Budget,
    /// Filesystem view.
    pub fs: ProjectFs,
    /// Maximum wall-clock time for one foreign kernel call.
    pub foreign_timeout: Duration,
    /// Maximum captured bytes per foreign stream.
    pub foreign_output_limit: usize,
    /// Registered foreign kernels (built-in Python/Node plus explicit providers).
    pub kernel_registry: marqdo_foreign::KernelRegistry,
    output: Vec<u8>,
    trace_id: u64,
    /// Explicitly trusted, in-process native plugins.
    plugins: Vec<PluginSlot>,
    /// Complete export name -> index into `plugins` (ADR-0010).
    plugin_exports: BTreeMap<String, usize>,
    /// Trusted vendor capability policy entries for the broker.
    vendor_capabilities: BTreeSet<String>,
    /// Extra TLS roots explicitly trusted by the embedder (DER).
    tls_extra_roots: Vec<CertificateDer<'static>>,
    /// Shared audit log for plugin capability requests.
    broker_audit: Arc<Mutex<Vec<CapabilityAudit>>>,
    /// Host-issued opaque plugin handles.
    pub handles: PluginHandleTable,
    /// Program stderr captured separately from stdout and diagnostics.
    stderr: Vec<u8>,
    /// Host-owned resource/stream table (ADR-0025).
    resources: ResourceTable,
    /// Registered in-process providers keyed by resource kind (ADR-0033).
    resource_providers: BTreeMap<String, (String, SharedResourceProvider)>,
    observation: Option<ObservationState>,
    observation_error: Option<String>,
    /// Immutable loaded-document snapshot for the read-only document builtins.
    documents: Vec<DocumentModule>,
}

struct PluginSlot {
    /// Package name used for capability grants.
    package: String,
    /// Artifact/manifest digest that produced this registration.
    manifest_digest: String,
    /// Complete export name -> declared signature.
    exports: BTreeMap<String, String>,
    plugin: PluginTransport,
}

enum PluginTransport {
    Native(LoadedPlugin),
    Worker(WorkerPlugin),
}

impl PluginTransport {
    fn invoke(
        &mut self,
        request: &marqdo_plugin_abi::WireRequest,
    ) -> Result<marqdo_plugin_abi::WireResponse, PluginError> {
        match self {
            PluginTransport::Native(plugin) => plugin.invoke(request),
            PluginTransport::Worker(plugin) => plugin.invoke(request),
        }
    }
}

impl StdHost {
    /// Create a host with the given mode and effective capabilities.
    pub fn new(
        mode: SandboxMode,
        capabilities: Capabilities,
        project_root: impl Into<std::path::PathBuf>,
    ) -> Self {
        let trace_id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos() as u64)
            .unwrap_or(0);
        Self {
            mode,
            platform: PlatformCapabilities::detect(),
            capabilities,
            budget: Budget::default(),
            fs: ProjectFs::new(project_root),
            foreign_timeout: Duration::from_secs(10),
            foreign_output_limit: 1024 * 1024,
            kernel_registry: marqdo_foreign::KernelRegistry::builtin(),
            output: Vec::new(),
            trace_id,
            plugins: Vec::new(),
            plugin_exports: BTreeMap::new(),
            vendor_capabilities: BTreeSet::new(),
            tls_extra_roots: Vec::new(),
            broker_audit: Arc::new(Mutex::new(Vec::new())),
            handles: PluginHandleTable::default(),
            stderr: Vec::new(),
            resources: ResourceTable::new(),
            resource_providers: BTreeMap::new(),
            observation: None,
            observation_error: None,
            documents: Vec::new(),
        }
    }

    /// Attach the immutable loaded-document snapshot for `document.outline`
    /// and `document.read`. The composition root builds it from the same
    /// `prepare` step as Analysis; the host only serves exact bytes.
    pub fn with_documents(mut self, documents: Vec<DocumentModule>) -> Self {
        self.documents = documents;
        self
    }

    /// Add one explicit TLS root certificate (DER) for `resource.open("tls")`.
    ///
    /// System roots are always tried first; this adds a private CA for
    /// embedders and tests. The certificate is a trust decision, not a grant:
    /// the exact host grant is still required.
    pub fn with_tls_ca(mut self, certificate: CertificateDer<'static>) -> Self {
        self.tls_extra_roots.push(certificate);
        self
    }

    /// Load a native plugin in-process after an explicit trust decision.
    ///
    /// In-process native code shares the host address space and is **not**
    /// sandboxed; this build has no isolated worker transport. The caller must
    /// pass `trusted = true` and grant the plugin capability. Every export is
    /// registered by its complete dotted name (ADR-0010); the whole load is
    /// rejected atomically if any name conflicts.
    pub fn load_plugin(
        &mut self,
        manifest: &PluginManifest,
        base_dir: &std::path::Path,
        trusted: bool,
    ) -> Result<Vec<String>, RuntimeError> {
        self.capabilities
            .check_plugin(&manifest.plugin.name, None)?;
        manifest.validate().map_err(map_plugin_error)?;
        let mut exports = BTreeMap::new();
        for export in &manifest.plugin.exports {
            if !export.name.contains('.') {
                return Err(RuntimeError::new(
                    ErrorCategory::PluginAbi,
                    None,
                    format!("plugin export `{}` must be namespaced", export.name),
                ));
            }
            if self.plugin_exports.contains_key(&export.name) {
                return Err(RuntimeError::new(
                    ErrorCategory::PluginFailure,
                    None,
                    format!(
                        "plugin export `{}` is already registered by another plugin",
                        export.name
                    ),
                ));
            }
            exports.insert(export.name.clone(), export.signature.clone());
        }
        let artifact = manifest
            .resolve_artifact(&HostTarget::current())
            .map_err(map_plugin_error)?;
        let manifest_digest = artifact.sha256.clone();
        let transport = match manifest.plugin.kind {
            PluginKind::Native => {
                if !trusted {
                    let mut error = RuntimeError::new(
                        ErrorCategory::PermissionDenied,
                        None,
                        "loading an in-process native plugin requires explicit trust",
                    );
                    error.push_effect(
                        "hint: use `kind: worker` for crash isolation, or pass --trust-native-plugin for in-process native code"
                            .to_string(),
                    );
                    return Err(error);
                }
                let mut broker = CapabilityBroker::with_audit(
                    self.capabilities.clone(),
                    Arc::clone(&self.broker_audit),
                )
                .with_fs(self.fs.clone());
                for capability in &self.vendor_capabilities {
                    broker.allow_vendor(capability.clone());
                }
                let package = manifest.plugin.name.clone();
                let options = LoadOptions {
                    host_target: HostTarget::current(),
                    capability_handler: Some(Box::new(move |capability, request| {
                        broker.execute(&package, capability, request)
                    })),
                };
                PluginTransport::Native(
                    LoadedPlugin::open_with(manifest, base_dir, options)
                        .map_err(map_plugin_error)?,
                )
            }
            PluginKind::Worker => {
                let mut broker = CapabilityBroker::with_audit(
                    self.capabilities.clone(),
                    Arc::clone(&self.broker_audit),
                )
                .with_fs(self.fs.clone());
                for capability in &self.vendor_capabilities {
                    broker.allow_vendor(capability.clone());
                }
                let package = manifest.plugin.name.clone();
                let handler: CapabilityHandler = Box::new(move |capability, request| {
                    broker.execute(&package, capability, request)
                });
                PluginTransport::Worker(
                    WorkerPlugin::spawn(manifest, base_dir, Some(handler))
                        .map_err(map_plugin_error)?,
                )
            }
            PluginKind::Wasm => {
                return Err(RuntimeError::new(
                    ErrorCategory::KernelUnavailable,
                    None,
                    "plugin kind `wasm` is not supported in this build",
                ))
            }
        };
        let index = self.plugins.len();
        self.plugins.push(PluginSlot {
            package: manifest.plugin.name.clone(),
            manifest_digest,
            exports: exports.clone(),
            plugin: transport,
        });
        let names: Vec<String> = exports.keys().cloned().collect();
        for name in &names {
            self.plugin_exports.insert(name.clone(), index);
        }
        Ok(names)
    }

    /// Trust a vendor capability for future plugin loads.
    pub fn allow_vendor_capability(&mut self, capability: impl Into<String>) {
        self.vendor_capabilities.insert(capability.into());
    }

    /// Registered plugin exports as `(complete name, signature, digest, package)`.
    pub fn plugin_exports(&self) -> Vec<(String, String, String, String)> {
        let mut exports = Vec::new();
        for slot in &self.plugins {
            for (name, signature) in &slot.exports {
                exports.push((
                    name.clone(),
                    signature.clone(),
                    slot.manifest_digest.clone(),
                    slot.package.clone(),
                ));
            }
        }
        exports.sort();
        exports
    }

    /// Audited plugin capability decisions.
    pub fn capability_audit(&self) -> Vec<CapabilityAudit> {
        self.broker_audit
            .lock()
            .map(|audit| audit.clone())
            .unwrap_or_default()
    }

    /// Register an explicit external foreign-kernel provider.
    pub fn register_kernel(
        &mut self,
        descriptor: marqdo_foreign::KernelDescriptor,
    ) -> Result<(), RuntimeError> {
        self.kernel_registry.register(descriptor).map_err(|error| {
            RuntimeError::new(ErrorCategory::KernelUnavailable, None, error.to_string())
        })
    }

    /// Install the typed observation sink and policy (RFC-OBS-0001).
    ///
    /// Without this call the host has no observation state: it does not
    /// allocate events, clone values or serialize anything.
    pub fn with_observation(
        mut self,
        config: ObservationConfig,
        sink: Box<dyn ObservationSink>,
    ) -> Self {
        self.observation = Some(ObservationState::new(config, sink));
        self
    }

    /// The installed observation policy, when event mode is active.
    pub fn observation_config(&self) -> Option<&ObservationConfig> {
        self.observation.as_ref().map(|state| &state.config)
    }

    /// A saved observation transport failure (if any).
    ///
    /// The interpreter surfaces this at the next budget boundary; the CLI also
    /// checks it after the run so a successful return cannot mask a dead
    /// event pipe.
    pub fn observation_failure(&self) -> Option<&str> {
        self.observation_error.as_deref()
    }

    fn emit_observation(
        &mut self,
        event: ObservationEvent<'_>,
        critical: bool,
    ) -> Result<(), RuntimeError> {
        let Some(state) = self.observation.as_mut() else {
            return Ok(());
        };
        let mut pending = Some(event);
        if !critical {
            if state.is_truncated() {
                return Ok(());
            }
            let estimate = estimate_event_bytes(pending.as_ref().expect("event present"));
            if !state.admit(estimate) {
                let reason = state.truncation_reason(estimate);
                let limit = state.limit_for(reason);
                let written = state.written();
                pending = Some(ObservationEvent::ObservationTruncated {
                    reason,
                    limit,
                    written,
                    dropped: None,
                });
            }
        }
        let result = match pending {
            Some(event) => state.sink.emit(event),
            None => Ok(()),
        };
        match result {
            Ok(()) => Ok(()),
            Err(error) => Err(self.record_observation_error(error)),
        }
    }

    fn record_observation_error(&mut self, error: ObservationError) -> RuntimeError {
        self.observation_error = Some(error.message.clone());
        error.into_runtime_error()
    }

    pub(crate) fn observe_effect(
        &mut self,
        operation: &str,
        result_code: &str,
        ctx: &ExecutionContext,
    ) {
        let frame_id = self
            .observation
            .as_ref()
            .and_then(ObservationState::parent_frame);
        let result = self.emit_observation(
            ObservationEvent::Effect {
                frame_id,
                operation,
                result_code,
                module_id: &ctx.module_id,
                span: ctx.span,
            },
            false,
        );
        // Effect recording is an existing infallible path. The failure is
        // stored and surfaced by the next fuel/deadline boundary and by the
        // CLI after the run; it is never silently forgotten.
        let _ = result;
    }

    /// Override the budget.
    pub fn with_budget(mut self, budget: Budget) -> Self {
        self.budget = budget;
        self
    }

    /// Current execution context for a call site.
    pub fn context(&self, module: impl Into<String>, span: Option<Span>) -> ExecutionContext {
        ExecutionContext::new(module, span).with_trace_id(self.trace_id)
    }

    /// Buffered program output without consuming it.
    pub fn output(&self) -> &[u8] {
        &self.output
    }

    /// Attach run-scoped stdin bytes at assembly time (composition root).
    ///
    /// This does not start a thread, spawn a process or read a hidden second
    /// channel. A program reads these bytes only through `stdio/stdin`.
    pub fn with_stdin(mut self, bytes: impl Into<Vec<u8>>) -> Self {
        self.resources.set_stdin(bytes.into());
        self
    }

    /// Buffered program stderr without consuming it.
    pub fn error(&self) -> &[u8] {
        &self.stderr
    }

    /// Take buffered program stderr.
    pub fn take_error(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.stderr)
    }

    fn dispatch(
        &mut self,
        op: HostOp,
        args: Vec<Value>,
        ctx: &ExecutionContext,
    ) -> Result<Value, RuntimeError> {
        dispatch::dispatch(self, op, args, ctx)
    }

    fn op_fs_read(
        &mut self,
        args: Vec<Value>,
        ctx: &ExecutionContext,
    ) -> Result<Value, RuntimeError> {
        let path = expect_text(&args, 0, "fs.read path", ctx.span)?;
        self.capabilities.check_read(&path, ctx.span)?;
        let contents = self.fs.read(&path, ctx.span)?;
        self.budget.consume_output(contents.len(), ctx.span)?;
        Ok(Value::Text(contents))
    }

    fn op_plugin_invoke(
        &mut self,
        args: Vec<Value>,
        ctx: &ExecutionContext,
    ) -> Result<Value, RuntimeError> {
        if args.len() != 2 {
            return Err(arity(ctx.span, "plugin.invoke", 2, args.len()));
        }
        let Value::Text(export_name) = &args[0] else {
            return Err(RuntimeError::type_error(
                ctx.span,
                "plugin export name must be Text",
            ));
        };
        let Value::Map(named_args) = &args[1] else {
            return Err(RuntimeError::type_error(
                ctx.span,
                "plugin call arguments must be named",
            ));
        };
        let Some(index) = self.plugin_exports.get(export_name).copied() else {
            return Err(RuntimeError::new(
                ErrorCategory::UnknownSymbol,
                ctx.span,
                format!("no plugin export `{export_name}` is loaded"),
            ));
        };
        let package = self.plugins[index].package.clone();
        self.capabilities.check_plugin(&package, ctx.span)?;
        let mut request = marqdo_plugin_abi::WireRequest::new(export_name.clone());
        for (name, value) in named_args {
            request = request.with_arg(name.clone(), value);
        }
        let response = self.plugins[index]
            .plugin
            .invoke(&request)
            .map_err(map_plugin_error)?;
        let value = response.typed_value().map_err(map_plugin_error)?;
        if let Some(value) = &value {
            if contains_plugin_handle(value) {
                return Err(RuntimeError::new(
                    ErrorCategory::PluginFailure,
                    ctx.span,
                    "plugin_handle.untrusted: plugin output may not mint host handles",
                ));
            }
        }
        Ok(value.unwrap_or(Value::Unit))
    }

    fn op_fs_write(
        &mut self,
        args: Vec<Value>,
        ctx: &ExecutionContext,
    ) -> Result<Value, RuntimeError> {
        let path = expect_text(&args, 0, "fs.write path", ctx.span)?;
        let contents = expect_text(&args, 1, "fs.write contents", ctx.span)?;
        self.capabilities.check_write(&path, ctx.span)?;
        self.fs.write(&path, &contents, ctx.span)?;
        Ok(Value::Unit)
    }
}

impl Host for StdHost {
    fn invoke(
        &mut self,
        op: HostOp,
        args: Vec<Value>,
        ctx: &ExecutionContext,
    ) -> Result<Value, RuntimeError> {
        dispatch::invoke(self, op, args, ctx)
    }

    fn resource_open(
        &mut self,
        kind: &str,
        descriptor: &str,
        rights: &[String],
        ctx: &ExecutionContext,
    ) -> Result<Value, RuntimeError> {
        self.open_resource_stream(kind, descriptor, rights, ctx)
    }

    fn resource_read(
        &mut self,
        handle: ResourceHandle,
        max_bytes: usize,
        ctx: &ExecutionContext,
    ) -> Result<ResourceRead, RuntimeError> {
        let read = self.resources.read(handle, max_bytes, ctx.span)?;
        self.observe_effect("resource.read", "ok", ctx);
        Ok(read)
    }

    fn resource_write(
        &mut self,
        handle: ResourceHandle,
        bytes: &[u8],
        ctx: &ExecutionContext,
    ) -> Result<usize, RuntimeError> {
        let kind = self.resources.kind(handle, ctx.span)?;
        let stdio = self.resources.stdio_name(handle, ctx.span)?;
        let count = self.resources.write(handle, bytes, ctx.span)?;
        if kind == "stdio" {
            self.budget.consume_output(count, ctx.span)?;
            if stdio == Some("stderr") {
                self.stderr.extend_from_slice(&bytes[..count]);
            } else {
                self.output.extend_from_slice(&bytes[..count]);
            }
            // Real-time boundary: emit exactly the bytes the host just
            // committed, at this write, never by splitting the final buffer.
            let committed = &bytes[..count];
            for chunk in committed.chunks(crate::observe::MAX_STREAM_CHUNK_BYTES) {
                let event = if stdio == Some("stderr") {
                    ObservationEvent::StderrChunk { data: chunk }
                } else {
                    ObservationEvent::StdoutChunk { data: chunk }
                };
                self.emit_observation(event, true)?;
            }
        }
        self.observe_effect("resource.write", "ok", ctx);
        Ok(count)
    }

    fn resource_close(
        &mut self,
        handle: ResourceHandle,
        ctx: &ExecutionContext,
    ) -> Result<(), RuntimeError> {
        if let Some((relative, bytes)) = self.resources.pending_file_write(handle, ctx.span)? {
            self.fs.write_bytes(&relative, &bytes, ctx.span)?;
        }
        self.resources.close(handle, ctx.span)?;
        self.observe_effect("resource.close", "ok", ctx);
        Ok(())
    }

    fn resource_accept(
        &mut self,
        handle: ResourceHandle,
        ctx: &ExecutionContext,
    ) -> Result<Value, RuntimeError> {
        let accepted = self.resources.accept(handle, ctx.span)?;
        self.observe_effect("resource.accept", "ok", ctx);
        let mut map = BTreeMap::new();
        map.insert("ok".to_string(), Value::Bool(true));
        map.insert("value".to_string(), Value::Resource(accepted));
        Ok(Value::Map(map))
    }

    fn resource_request(
        &mut self,
        operation: &str,
        args: Vec<Value>,
        ctx: &ExecutionContext,
    ) -> Result<Value, RuntimeError> {
        self.request_compatibility_operation(operation, args, ctx)
    }

    fn document_outline(
        &mut self,
        module: Option<&str>,
        parent: Option<&str>,
        limit: usize,
        ctx: &ExecutionContext,
    ) -> Result<Value, RuntimeError> {
        const DEFAULT_LIMIT: usize = 1024;
        const MAX_LIMIT: usize = 4096;
        let module_id = module.unwrap_or(&ctx.module_id);
        let Some(document) = self
            .documents
            .iter()
            .find(|candidate| candidate.id == module_id)
        else {
            return Ok(document_failure(
                "document.not_loaded",
                format!("module `{module_id}` is not part of the loaded snapshot"),
            ));
        };
        let limit = if limit == 0 { DEFAULT_LIMIT } else { limit };
        if limit > MAX_LIMIT {
            return Ok(document_failure(
                "document.too_large",
                format!("outline limit {limit} exceeds the maximum {MAX_LIMIT}"),
            ));
        }
        let units: Vec<_> = document
            .units
            .iter()
            .filter(|unit| match parent.filter(|value| !value.is_empty()) {
                None => true,
                Some(parent) => unit.parent_id.as_deref() == Some(parent),
            })
            .collect();
        if units.len() > limit {
            return Ok(document_failure(
                "document.too_large",
                format!(
                    "{} matching units exceed the outline limit {limit}",
                    units.len()
                ),
            ));
        }
        let projected = units
            .iter()
            .map(|unit| {
                let mut entry = BTreeMap::new();
                entry.insert("id".to_string(), Value::text(unit.id.clone()));
                entry.insert(
                    "path".to_string(),
                    Value::List(
                        unit.path
                            .iter()
                            .map(|part| Value::text(part.clone()))
                            .collect(),
                    ),
                );
                entry.insert(
                    "parent_id".to_string(),
                    match &unit.parent_id {
                        Some(parent) => Value::text(parent.clone()),
                        None => Value::None,
                    },
                );
                entry.insert("level".to_string(), Value::int(unit.level as i64));
                entry.insert("mode".to_string(), Value::text(unit.mode.clone()));
                entry.insert(
                    "anchors".to_string(),
                    Value::List(
                        unit.anchors
                            .iter()
                            .map(|anchor| Value::text(anchor.clone()))
                            .collect(),
                    ),
                );
                entry.insert("span".to_string(), span_value(unit.span));
                entry.insert(
                    "heading_span".to_string(),
                    match unit.heading_span {
                        Some(span) => span_value(span),
                        None => Value::None,
                    },
                );
                Value::Map(entry)
            })
            .collect();
        let mut result = BTreeMap::new();
        result.insert("ok".to_string(), Value::Bool(true));
        result.insert("module".to_string(), Value::text(document.id.clone()));
        result.insert(
            "source_digest".to_string(),
            Value::text(document.source_digest.clone()),
        );
        result.insert("count".to_string(), Value::int(units.len() as i64));
        result.insert("units".to_string(), Value::List(projected));
        Ok(Value::Map(result))
    }

    fn document_read(
        &mut self,
        module: &str,
        unit: &str,
        expected_digest: Option<&str>,
        max_bytes: usize,
        ctx: &ExecutionContext,
    ) -> Result<Value, RuntimeError> {
        const DEFAULT_MAX_BYTES: usize = 256 * 1024;
        const MAX_READ_BYTES: usize = 1024 * 1024;
        let Some(document) = self
            .documents
            .iter()
            .find(|candidate| candidate.id == module)
        else {
            return Ok(document_failure(
                "document.not_loaded",
                format!("module `{module}` is not part of the loaded snapshot"),
            ));
        };
        if let Some(expected) = expected_digest.filter(|value| !value.is_empty()) {
            if expected != document.source_digest {
                return Ok(document_failure(
                    "document.stale_source",
                    format!(
                        "expected source digest {expected}, loaded snapshot is {}",
                        document.source_digest
                    ),
                ));
            }
        }
        let Some(selected) = document
            .units
            .iter()
            .find(|candidate| candidate.id == unit)
            .or_else(|| {
                document
                    .units
                    .iter()
                    .find(|candidate| candidate.anchors.iter().any(|anchor| anchor == unit))
            })
        else {
            return Ok(document_failure(
                "document.unknown_unit",
                format!("module `{module}` has no unit or anchor `{unit}`"),
            ));
        };
        let max_bytes = if max_bytes == 0 {
            DEFAULT_MAX_BYTES
        } else {
            max_bytes
        };
        if max_bytes > MAX_READ_BYTES {
            return Ok(document_failure(
                "document.too_large",
                format!("max_bytes {max_bytes} exceeds the maximum {MAX_READ_BYTES}"),
            ));
        }
        let span = selected.span;
        if span.end < span.start || span.end > document.source.len() {
            return Ok(document_failure(
                "document.invalid_request",
                "the selected section span is outside the snapshot source".to_string(),
            ));
        }
        if span.end - span.start > max_bytes {
            return Ok(document_failure(
                "document.too_large",
                format!(
                    "section is {} bytes, above max_bytes {max_bytes}",
                    span.end - span.start
                ),
            ));
        }
        let Some(text) = document.source.get(span.start..span.end) else {
            return Ok(document_failure(
                "document.invalid_request",
                "the selected section span is not on UTF-8 boundaries".to_string(),
            ));
        };
        let mut result = BTreeMap::new();
        result.insert("ok".to_string(), Value::Bool(true));
        result.insert("module".to_string(), Value::text(document.id.clone()));
        result.insert("unit".to_string(), Value::text(selected.id.clone()));
        result.insert(
            "anchors".to_string(),
            Value::List(
                selected
                    .anchors
                    .iter()
                    .map(|anchor| Value::text(anchor.clone()))
                    .collect(),
            ),
        );
        result.insert(
            "source_digest".to_string(),
            Value::text(document.source_digest.clone()),
        );
        result.insert("span".to_string(), span_value(span));
        result.insert("text".to_string(), Value::text(text.to_string()));
        let _ = ctx;
        Ok(Value::Map(result))
    }

    fn document_table(
        &mut self,
        module: &str,
        unit: &str,
        index: Option<i64>,
        expected_digest: Option<&str>,
        ctx: &ExecutionContext,
    ) -> Result<Value, RuntimeError> {
        const MAX_TABLE_COLUMNS: usize = 1024;
        const MAX_TABLE_ROWS: usize = 100_000;
        const MAX_TABLE_CELLS: usize = 500_000;
        let _ = ctx;
        if unit.is_empty() {
            return Ok(document_failure(
                "document.invalid_request",
                "table unit or anchor must not be empty".to_string(),
            ));
        }
        let Some(document) = self
            .documents
            .iter()
            .find(|candidate| candidate.id == module)
        else {
            return Ok(document_failure(
                "document.not_loaded",
                format!(
                    "module `{module}` is not part of the loaded snapshot; declare it in front matter `import:`"
                ),
            ));
        };
        if let Some(expected) = expected_digest.filter(|value| !value.is_empty()) {
            if expected != document.source_digest {
                return Ok(document_failure(
                    "document.stale_source",
                    format!(
                        "expected source digest {expected}, loaded snapshot is {}",
                        document.source_digest
                    ),
                ));
            }
        }
        let selected = if unit == "#" {
            document.units.iter().find(|candidate| candidate.level == 0)
        } else {
            let anchor_key = unit.strip_prefix('#').unwrap_or(unit);
            document
                .units
                .iter()
                .find(|candidate| candidate.id == unit)
                .or_else(|| {
                    document.units.iter().find(|candidate| {
                        candidate.anchors.iter().any(|anchor| anchor == anchor_key)
                    })
                })
        };
        let Some(selected) = selected else {
            return Ok(document_failure(
                "document.unknown_unit",
                format!("module `{module}` has no unit or anchor `{unit}`"),
            ));
        };
        if let Some(idx) = index {
            if idx < 0 {
                return Ok(document_failure(
                    "document.invalid_request",
                    format!("table index {idx} must be a non-negative integer"),
                ));
            }
        }
        let unit_tables: Vec<_> = document
            .tables
            .iter()
            .filter(|table| table.unit_id == selected.id)
            .collect();
        let table_count = unit_tables.len();
        if table_count == 0 {
            let mut failure = BTreeMap::new();
            failure.insert("ok".to_string(), Value::Bool(false));
            failure.insert("code".to_string(), Value::text("document.no_table"));
            failure.insert(
                "message".to_string(),
                Value::text(format!(
                    "unit `{}` in module `{module}` contains no GFM table",
                    selected.id
                )),
            );
            failure.insert("module".to_string(), Value::text(document.id.clone()));
            failure.insert("unit".to_string(), Value::text(selected.id.clone()));
            failure.insert("table_count".to_string(), Value::int(0));
            return Ok(Value::Map(failure));
        }
        let chosen_index = match index {
            None => {
                if table_count == 1 {
                    0
                } else {
                    let mut failure = BTreeMap::new();
                    failure.insert("ok".to_string(), Value::Bool(false));
                    failure.insert("code".to_string(), Value::text("document.ambiguous_table"));
                    failure.insert(
                        "message".to_string(),
                        Value::text(format!(
                            "unit `{}` contains {table_count} GFM tables; pass an explicit 0-based index in 0..{}",
                            selected.id,
                            table_count - 1
                        )),
                    );
                    failure.insert("module".to_string(), Value::text(document.id.clone()));
                    failure.insert("unit".to_string(), Value::text(selected.id.clone()));
                    failure.insert("table_count".to_string(), Value::int(table_count as i64));
                    return Ok(Value::Map(failure));
                }
            }
            Some(idx) => {
                let candidate = usize::try_from(idx).ok();
                match candidate {
                    Some(position) if position < table_count => position,
                    _ => {
                        let mut failure = BTreeMap::new();
                        failure.insert("ok".to_string(), Value::Bool(false));
                        failure.insert(
                            "code".to_string(),
                            Value::text("document.table_out_of_range"),
                        );
                        failure.insert(
                            "message".to_string(),
                            Value::text(format!(
                                "table index {idx} is out of range for unit `{}` (valid 0-based range: 0..{})",
                                selected.id,
                                table_count - 1
                            )),
                        );
                        failure.insert("module".to_string(), Value::text(document.id.clone()));
                        failure.insert("unit".to_string(), Value::text(selected.id.clone()));
                        failure.insert("index".to_string(), Value::int(idx));
                        failure.insert("table_count".to_string(), Value::int(table_count as i64));
                        return Ok(Value::Map(failure));
                    }
                }
            }
        };
        let table = unit_tables[chosen_index];
        if table.header.len() > MAX_TABLE_COLUMNS
            || table.rows.len() > MAX_TABLE_ROWS
            || table.header.len().saturating_mul(table.rows.len()) > MAX_TABLE_CELLS
        {
            return Ok(document_failure(
                "document.too_large",
                format!(
                    "table in unit `{}` ({} columns, {} rows) exceeds table budget (max {MAX_TABLE_COLUMNS} columns, {MAX_TABLE_ROWS} rows, {MAX_TABLE_CELLS} cells)",
                    selected.id,
                    table.header.len(),
                    table.rows.len()
                ),
            ));
        }
        let value = Value::Table(marqdo_value::Table {
            header: table.header.clone(),
            rows: table
                .rows
                .iter()
                .map(|row| row.iter().map(|cell| Value::text(cell.clone())).collect())
                .collect(),
        });
        let mut result = BTreeMap::new();
        result.insert("ok".to_string(), Value::Bool(true));
        result.insert("module".to_string(), Value::text(document.id.clone()));
        result.insert("unit".to_string(), Value::text(selected.id.clone()));
        result.insert(
            "anchors".to_string(),
            Value::List(
                selected
                    .anchors
                    .iter()
                    .map(|anchor| Value::text(anchor.clone()))
                    .collect(),
            ),
        );
        result.insert(
            "source_digest".to_string(),
            Value::text(document.source_digest.clone()),
        );
        result.insert("index".to_string(), Value::int(chosen_index as i64));
        result.insert("table_count".to_string(), Value::int(table_count as i64));
        result.insert("span".to_string(), span_value(table.span));
        result.insert(
            "alignments".to_string(),
            Value::List(
                table
                    .alignments
                    .iter()
                    .map(|alignment| Value::text(alignment.clone()))
                    .collect(),
            ),
        );
        result.insert("table".to_string(), value);
        Ok(Value::Map(result))
    }

    fn consume_fuel(&mut self, amount: u64, span: Option<Span>) -> Result<(), RuntimeError> {
        if let Some(message) = &self.observation_error {
            return Err(RuntimeError::new(
                ErrorCategory::Observation,
                span,
                format!("observe.transport_failed: {message}"),
            ));
        }
        self.budget.consume_fuel(amount, span)
    }

    fn check_stack(&self, depth: usize, span: Option<Span>) -> Result<(), RuntimeError> {
        self.budget.check_stack(depth, span)
    }

    fn check_deadline(&self, span: Option<Span>) -> Result<(), RuntimeError> {
        if let Some(message) = &self.observation_error {
            return Err(RuntimeError::new(
                ErrorCategory::Observation,
                span,
                format!("observe.transport_failed: {message}"),
            ));
        }
        self.budget.check_deadline(span)
    }

    fn observation_enabled(&self) -> bool {
        self.observation.is_some()
    }

    fn observation_begin_frame(
        &mut self,
        function_id: &str,
        module_id: &str,
        span: Option<Span>,
    ) -> Result<Option<FrameId>, RuntimeError> {
        let Some(state) = self.observation.as_mut() else {
            return Ok(None);
        };
        let frame_id = state.begin_frame();
        let parent_frame_id = state.parent_frame();
        state.push_frame(frame_id);
        self.emit_observation(
            ObservationEvent::CallEnter {
                frame_id,
                parent_frame_id,
                function_id,
                module_id,
                span,
            },
            false,
        )?;
        Ok(Some(frame_id))
    }

    fn observation_end_frame(
        &mut self,
        frame_id: Option<FrameId>,
        status: &str,
        module_id: &str,
        span: Option<Span>,
    ) -> Result<(), RuntimeError> {
        let Some(frame_id) = frame_id else {
            return Ok(());
        };
        if let Some(state) = self.observation.as_mut() {
            state.pop_frame(frame_id);
        }
        self.emit_observation(
            ObservationEvent::CallExit {
                frame_id,
                status,
                module_id,
                span,
            },
            false,
        )
    }

    fn observe_runtime(&mut self, event: RuntimeObservation<'_>) -> Result<(), RuntimeError> {
        if self.observation.is_none() {
            return Ok(());
        }
        match event {
            RuntimeObservation::Effect {
                operation,
                module_id,
                span,
            } => {
                self.observe_effect(operation, "ok", &ExecutionContext::new(module_id, span));
                Ok(())
            }
            RuntimeObservation::Return {
                frame_id,
                value_type,
                module_id,
                span,
            } => {
                let Some(frame_id) = frame_id else {
                    return Ok(());
                };
                self.emit_observation(
                    ObservationEvent::Return {
                        frame_id,
                        value_type,
                        module_id,
                        span,
                    },
                    false,
                )
            }
            RuntimeObservation::BranchEval {
                frame_id,
                result,
                module_id,
                span,
            } => {
                let Some(frame_id) = frame_id else {
                    return Ok(());
                };
                self.emit_observation(
                    ObservationEvent::BranchEval {
                        frame_id,
                        result,
                        module_id,
                        span,
                    },
                    false,
                )
            }
            RuntimeObservation::LoopIteration {
                frame_id,
                decision,
                module_id,
                span,
            } => {
                let Some(frame_id) = frame_id else {
                    return Ok(());
                };
                self.emit_observation(
                    ObservationEvent::LoopIteration {
                        frame_id,
                        decision,
                        module_id,
                        span,
                    },
                    false,
                )
            }
            RuntimeObservation::LoopTransfer {
                frame_id,
                transfer,
                module_id,
                span,
            } => {
                let Some(frame_id) = frame_id else {
                    return Ok(());
                };
                self.emit_observation(
                    ObservationEvent::LoopTransfer {
                        frame_id,
                        transfer,
                        module_id,
                        span,
                    },
                    false,
                )
            }
            RuntimeObservation::VariableAssigned {
                frame_id,
                name,
                value,
                module_id,
                span,
            } => {
                let Some(frame_id) = frame_id else {
                    return Ok(());
                };
                let Some(config) = self.observation.as_ref().map(|state| &state.config) else {
                    return Ok(());
                };
                let selected = config.selected_variables.contains(name);
                let (value_state, observed) = encode_value(config, selected, value);
                self.emit_observation(
                    ObservationEvent::VariableAssigned {
                        frame_id,
                        name,
                        value_type: value.type_name(),
                        module_id,
                        span,
                        value_state,
                        value: observed,
                    },
                    false,
                )
            }
            RuntimeObservation::ParameterBound {
                frame_id,
                name,
                source,
                value,
                module_id,
                span,
            } => {
                let Some(frame_id) = frame_id else {
                    return Ok(());
                };
                let Some(config) = self.observation.as_ref().map(|state| &state.config) else {
                    return Ok(());
                };
                let selected = config.selected_parameters.contains(name);
                let (value_state, observed) = encode_value(config, selected, value);
                self.emit_observation(
                    ObservationEvent::ParameterObserved {
                        frame_id,
                        name,
                        source,
                        value_type: value.type_name(),
                        module_id,
                        span,
                        value_state,
                        value: observed,
                    },
                    false,
                )
            }
        }
    }

    fn take_output(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.output)
    }
}

fn map_plugin_error(error: PluginError) -> RuntimeError {
    let category = match error.kind {
        PluginErrorKind::Abi => ErrorCategory::PluginAbi,
        PluginErrorKind::Capability => ErrorCategory::PermissionDenied,
        PluginErrorKind::Wire => ErrorCategory::Type,
        PluginErrorKind::Unsupported => ErrorCategory::KernelUnavailable,
        _ => ErrorCategory::PluginFailure,
    };
    RuntimeError::new(category, None, format!("{}: {}", error.code, error.message))
}

/// Type-checked argument helper.
pub fn expect_text(
    args: &[Value],
    index: usize,
    what: &str,
    span: Option<Span>,
) -> Result<String, RuntimeError> {
    match args.get(index) {
        Some(Value::Text(text)) => Ok(text.clone()),
        Some(other) => Err(RuntimeError::type_error(
            span,
            format!("{what} must be Text, got {}", other.type_name()),
        )),
        None => Err(arity(span, what, index + 1, args.len())),
    }
}

/// Arity error helper.
pub fn arity(span: Option<Span>, name: &str, expected: usize, actual: usize) -> RuntimeError {
    use marqdo_value::guidance::{Applicability, Guidance, RetrySafety, Suggestion};
    let mut error = RuntimeError::new(
        ErrorCategory::Arity,
        span,
        format!("`{name}` expects {expected} argument(s), got {actual}"),
    );
    error = error.with_guidance(
        Guidance::new(format!(
            "the real signature of `{name}` accepts {expected} argument(s), but the call supplied {actual}"
        ))
        .with_facts(
            serde_json::json!({"arguments": expected}),
            serde_json::json!({"arguments": actual}),
        )
        .with_retry(RetrySafety::Conditional)
        .with_suggestion(Suggestion::Inspect {
            applicability: Applicability::Exact,
            message: "inspect the real function signature and bind the declared parameters".to_string(),
            argv: None,
        }),
    );
    error
}

/// Project one exact byte span as `{start, end}`.
fn span_value(span: Span) -> Value {
    let mut value = BTreeMap::new();
    value.insert("start".to_string(), Value::int(span.start as i64));
    value.insert("end".to_string(), Value::int(span.end as i64));
    Value::Map(value)
}

/// One structured document-access failure (never an execution crash).
fn document_failure(code: &str, message: String) -> Value {
    let mut value = BTreeMap::new();
    value.insert("ok".to_string(), Value::Bool(false));
    value.insert("code".to_string(), Value::text(code.to_string()));
    value.insert("message".to_string(), Value::text(message));
    Value::Map(value)
}
