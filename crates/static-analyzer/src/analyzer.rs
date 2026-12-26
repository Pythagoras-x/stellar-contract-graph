use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

use graph_core::{
    CallGraph, CallKind, ContractKind, FeeBreakdown, GraphEdge, GraphMode, GraphNode, NodeStatus,
};
use quote::ToTokens;
use syn::visit::{self, Visit};
use syn::{Expr, ExprCall, ExprMacro, ExprMethodCall, ItemImpl, ItemMod, ItemStruct, Pat, Stmt};
use thiserror::Error;
use walkdir::WalkDir;

#[derive(Debug, Error)]
pub enum AnalyzerError {
    #[error("Manifest not found at {0}")]
    ManifestNotFound(PathBuf),
    #[error("Failed to read Cargo metadata: {0}")]
    Metadata(String),
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone)]
struct CrateInfo {
    name: String,
    root: PathBuf,
    is_soroban: bool,
}

#[derive(Debug, Clone)]
struct DiscoveredCall {
    target_hint: String,
    function: String,
    call_kind: CallKind,
    target_kind: ContractKind,
    source_location: String,
    resolved: bool,
}

/// Statically analyzes a Soroban Cargo workspace and produces a cross-contract dependency `CallGraph`.
pub fn analyze_workspace(manifest_or_dir: &Path) -> Result<CallGraph, AnalyzerError> {
    let manifest_path = if manifest_or_dir.is_dir() {
        manifest_or_dir.join("Cargo.toml")
    } else {
        manifest_or_dir.to_path_buf()
    };

    if !manifest_path.exists() {
        return Err(AnalyzerError::ManifestNotFound(manifest_path));
    }

    let workspace_root = manifest_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();

    let crates = load_workspace_crates(&manifest_path)?;
    let mut graph = CallGraph::new(
        GraphMode::StaticWorkspace,
        format!(
            "Workspace: {}",
            workspace_root
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("soroban-workspace")
        ),
    );
    graph.metadata.workspace_root = Some(workspace_root.display().to_string());

    // Per-crate AST extraction
    let mut crate_exports: HashMap<String, Vec<String>> = HashMap::new();
    let mut crate_contract_names: HashMap<String, String> = HashMap::new();
    let mut crate_imports: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut crate_calls: HashMap<String, Vec<DiscoveredCall>> = HashMap::new();

    for krate in &crates {
        if !krate.is_soroban {
            continue;
        }
        let src_dir = krate.root.join("src");
        if !src_dir.exists() {
            continue;
        }

        let mut visitor = CrateAstVisitor {
            crate_name: krate.name.clone(),
            current_file: String::new(),
            current_mod: None,
            contract_struct: None,
            exported_functions: Vec::new(),
            imports: HashMap::new(),
            struct_fields: HashMap::new(),
            local_clients: HashMap::new(),
            calls: Vec::new(),
        };

        for entry in WalkDir::new(&src_dir)
            .into_iter()
            .filter_map(Result::ok)
            .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("rs"))
        {
            let rel_path = entry
                .path()
                .strip_prefix(&workspace_root)
                .unwrap_or(entry.path())
                .display()
                .to_string();
            if let Ok(content) = std::fs::read_to_string(entry.path()) {
                if let Ok(ast) = syn::parse_file(&content) {
                    visitor.current_file = rel_path;
                    visitor.local_clients.clear();
                    visitor.visit_file(&ast);
                }
            }
        }

        if let Some(cname) = visitor.contract_struct {
            crate_contract_names.insert(krate.name.clone(), cname);
        }
        crate_exports.insert(krate.name.clone(), visitor.exported_functions);
        crate_imports.insert(krate.name.clone(), visitor.imports);
        crate_calls.insert(krate.name.clone(), visitor.calls);
    }

    // Build lookup table for matching target hints (e.g. "oracle", "oracle_wasm", "OracleClient")
    // to workspace crate names.
    let soroban_crates: Vec<&CrateInfo> = crates.iter().filter(|c| c.is_soroban).collect();
    let mut node_map: HashMap<String, usize> = HashMap::new();

    for krate in &soroban_crates {
        let display = crate_contract_names
            .get(&krate.name)
            .cloned()
            .unwrap_or_else(|| krate.name.clone());
        let idx = graph.nodes.len();
        node_map.insert(krate.name.clone(), idx);
        graph.nodes.push(GraphNode {
            id: krate.name.clone(),
            contract_id: krate.name.clone(),
            label: display,
            function: None,
            exported_functions: crate_exports.get(&krate.name).cloned().unwrap_or_default(),
            args_preview: None,
            return_preview: None,
            status: NodeStatus::Success,
            error: None,
            depth: 0,
            kind: ContractKind::Contract,
            fee: FeeBreakdown::default(),
            source_location: Some(
                krate
                    .root
                    .strip_prefix(&workspace_root)
                    .unwrap_or(&krate.root)
                    .display()
                    .to_string(),
            ),
            events: vec![],
        });
    }

    // Resolve calls into edges (and external/SAC nodes if target is outside workspace)
    let mut seq = 1usize;
    let mut seen_edges: HashSet<(String, String, String)> = HashSet::new();

    for krate in &soroban_crates {
        let imports = crate_imports.get(&krate.name);
        let calls = match crate_calls.get(&krate.name) {
            Some(c) => c,
            None => continue,
        };

        for call in calls {
            let target_id = resolve_target_id(
                &call.target_hint,
                imports,
                &soroban_crates,
                &crate_contract_names,
            );

            if !node_map.contains_key(&target_id) {
                let idx = graph.nodes.len();
                node_map.insert(target_id.clone(), idx);
                graph.nodes.push(GraphNode {
                    id: target_id.clone(),
                    contract_id: target_id.clone(),
                    label: target_id.clone(),
                    function: None,
                    exported_functions: vec![],
                    args_preview: None,
                    return_preview: None,
                    status: if call.resolved {
                        NodeStatus::Success
                    } else {
                        NodeStatus::Unresolved
                    },
                    error: None,
                    depth: 0,
                    kind: call.target_kind,
                    fee: FeeBreakdown::default(),
                    source_location: None,
                    events: vec![],
                });
            }

            let key = (krate.name.clone(), target_id.clone(), call.function.clone());
            if seen_edges.insert(key) {
                graph.edges.push(GraphEdge {
                    id: format!("e{}", graph.edges.len()),
                    from: krate.name.clone(),
                    to: target_id,
                    function: call.function.clone(),
                    sequence: seq,
                    call_kind: call.call_kind,
                    is_failure_path: false,
                    source_location: Some(call.source_location.clone()),
                    label: None,
                });
                seq += 1;
            }
        }
    }

    assign_bfs_depths(&mut graph);

    let cycles = graph.detect_cycles();
    if !cycles.is_empty() {
        for cycle in cycles {
            graph
                .metadata
                .warnings
                .push(format!("Dependency cycle detected: {}", cycle.join(" -> ")));
        }
    }

    Ok(graph)
}

fn load_workspace_crates(manifest_path: &Path) -> Result<Vec<CrateInfo>, AnalyzerError> {
    let meta = cargo_metadata::MetadataCommand::new()
        .manifest_path(manifest_path)
        .no_deps()
        .exec()
        .map_err(|e| AnalyzerError::Metadata(e.to_string()))?;

    let mut crates = Vec::new();
    for pkg in meta.packages {
        let root = pkg
            .manifest_path
            .parent()
            .map(|p| p.as_std_path().to_path_buf())
            .unwrap_or_default();
        let is_soroban = pkg
            .dependencies
            .iter()
            .any(|d| d.name == "soroban-sdk" || d.name == "soroban_sdk");
        crates.push(CrateInfo {
            name: pkg.name,
            root,
            is_soroban,
        });
    }
    Ok(crates)
}

fn resolve_target_id(
    hint: &str,
    imports: Option<&HashMap<String, String>>,
    crates: &[&CrateInfo],
    contract_names: &HashMap<String, String>,
) -> String {
    let norm_hint = normalize_ident(hint);

    // 1. Check contractimport! map
    if let Some(imp) = imports {
        if let Some(mapped) = imp.get(hint).or_else(|| imp.get(&norm_hint)) {
            let norm_mapped = normalize_ident(mapped);
            for c in crates {
                if normalize_ident(&c.name) == norm_mapped {
                    return c.name.clone();
                }
            }
            return mapped.clone();
        }
    }

    // 2. Match against workspace crate names or #[contract] struct names
    for c in crates {
        if normalize_ident(&c.name) == norm_hint {
            return c.name.clone();
        }
        if let Some(cname) = contract_names.get(&c.name) {
            if normalize_ident(cname) == norm_hint {
                return c.name.clone();
            }
        }
    }

    // 3. SAC / token client
    if norm_hint.contains("token") || norm_hint.contains("stellarasset") {
        return "SAC (Token)".to_string();
    }

    hint.to_string()
}

fn normalize_ident(s: &str) -> String {
    s.to_lowercase()
        .replace(['-', '_'], "")
        .trim_end_matches("client")
        .trim_end_matches("contract")
        .to_string()
}

fn assign_bfs_depths(graph: &mut CallGraph) {
    let roots = graph.root_ids();
    let mut adj: HashMap<String, Vec<String>> = HashMap::new();
    for e in &graph.edges {
        adj.entry(e.from.clone()).or_default().push(e.to.clone());
    }
    let mut depth_map: HashMap<String, usize> = HashMap::new();
    let mut q: VecDeque<(String, usize)> = VecDeque::new();

    for r in roots {
        depth_map.insert(r.clone(), 0);
        q.push_back((r, 0));
    }

    while let Some((u, d)) = q.pop_front() {
        if let Some(neighbors) = adj.get(&u) {
            for v in neighbors {
                if !depth_map.contains_key(v) {
                    depth_map.insert(v.clone(), d + 1);
                    q.push_back((v.clone(), d + 1));
                }
            }
        }
    }

    for node in &mut graph.nodes {
        if let Some(&d) = depth_map.get(&node.id) {
            node.depth = d;
        }
    }
}

struct CrateAstVisitor {
    crate_name: String,
    current_file: String,
    current_mod: Option<String>,
    contract_struct: Option<String>,
    exported_functions: Vec<String>,
    imports: HashMap<String, String>,
    struct_fields: HashMap<String, (String, ContractKind, CallKind)>,
    local_clients: HashMap<String, (String, ContractKind, CallKind)>,
    calls: Vec<DiscoveredCall>,
}

impl CrateAstVisitor {
    fn loc(&self, line: usize) -> String {
        format!("{}:{}", self.current_file, line)
    }
}

impl<'ast> Visit<'ast> for CrateAstVisitor {
    fn visit_item_mod(&mut self, node: &'ast ItemMod) {
        let prev = self.current_mod.clone();
        self.current_mod = Some(node.ident.to_string());
        visit::visit_item_mod(self, node);
        self.current_mod = prev;
    }

    fn visit_item_struct(&mut self, node: &'ast ItemStruct) {
        let is_contract = node.attrs.iter().any(|a| {
            a.path()
                .segments
                .last()
                .map(|s| s.ident == "contract")
                .unwrap_or(false)
        });
        if is_contract && self.contract_struct.is_none() {
            self.contract_struct = Some(node.ident.to_string());
        }
        if let syn::Fields::Named(fields) = &node.fields {
            for field in &fields.named {
                if let Some(ident) = &field.ident {
                    if let Some(info) = extract_client_type(&field.ty) {
                        self.struct_fields.insert(ident.to_string(), info);
                    }
                }
            }
        }
        visit::visit_item_struct(self, node);
    }

    fn visit_item_fn(&mut self, node: &'ast syn::ItemFn) {
        let prev = self.local_clients.clone();
        self.register_fn_params(&node.sig.inputs);
        visit::visit_item_fn(self, node);
        self.local_clients = prev;
    }

    fn visit_item_impl(&mut self, node: &'ast ItemImpl) {
        let is_contractimpl = node.attrs.iter().any(|a| {
            a.path()
                .segments
                .last()
                .map(|s| s.ident == "contractimpl")
                .unwrap_or(false)
        });
        for item in &node.items {
            if let syn::ImplItem::Fn(f) = item {
                if is_contractimpl && matches!(f.vis, syn::Visibility::Public(_)) {
                    self.exported_functions.push(f.sig.ident.to_string());
                }
            }
        }
        visit::visit_item_impl(self, node);
    }

    fn visit_impl_item_fn(&mut self, node: &'ast syn::ImplItemFn) {
        let prev = self.local_clients.clone();
        self.register_fn_params(&node.sig.inputs);
        visit::visit_impl_item_fn(self, node);
        self.local_clients = prev;
    }

    fn visit_expr_macro(&mut self, node: &'ast ExprMacro) {
        self.handle_macro(&node.mac);
        visit::visit_expr_macro(self, node);
    }

    fn visit_item_macro(&mut self, node: &'ast syn::ItemMacro) {
        self.handle_macro(&node.mac);
        visit::visit_item_macro(self, node);
    }

    fn visit_stmt(&mut self, node: &'ast Stmt) {
        // Track `let client = OracleClient::new(&env, &id);`
        if let Stmt::Local(local) = node {
            if let Pat::Ident(pat_ident) = &local.pat {
                if let Some(init) = &local.init {
                    if let Some((target, kind, call_kind)) = extract_client_new(&init.expr) {
                        self.local_clients
                            .insert(pat_ident.ident.to_string(), (target, kind, call_kind));
                    }
                }
            }
        }
        visit::visit_stmt(self, node);
    }

    fn visit_expr_method_call(&mut self, node: &'ast ExprMethodCall) {
        let method = node.method.to_string();
        let line = node.method.span().start().line;

        // 1. Direct `env.invoke_contract(...)` or `env.try_invoke_contract(...)`
        if method == "invoke_contract" || method == "try_invoke_contract" {
            let target_hint = node
                .args
                .first()
                .map(|e| clean_expr_hint(&e.to_token_stream().to_string()))
                .unwrap_or_else(|| "dynamic_contract".to_string());
            let fn_name = node
                .args
                .get(1)
                .and_then(extract_symbol_arg)
                .unwrap_or_else(|| "dynamic_fn".to_string());

            self.calls.push(DiscoveredCall {
                target_hint,
                function: fn_name,
                call_kind: CallKind::InvokeContract,
                target_kind: ContractKind::Contract,
                source_location: self.loc(line),
                resolved: false,
            });
        }
        // 2. Method call on a tracked `client` variable or `self.client` field
        else if let Expr::Path(p) = &*node.receiver {
            if let Some(ident) = p.path.get_ident() {
                if let Some((target, target_kind, call_kind)) =
                    self.local_clients.get(&ident.to_string()).cloned()
                {
                    self.calls.push(DiscoveredCall {
                        target_hint: target,
                        function: method,
                        call_kind,
                        target_kind,
                        source_location: self.loc(line),
                        resolved: true,
                    });
                }
            }
        } else if let Expr::Field(ef) = &*node.receiver {
            if let (Expr::Path(base), syn::Member::Named(field_ident)) = (&*ef.base, &ef.member) {
                if base.path.is_ident("self") {
                    if let Some((target, target_kind, call_kind)) =
                        self.struct_fields.get(&field_ident.to_string()).cloned()
                    {
                        self.calls.push(DiscoveredCall {
                            target_hint: target,
                            function: method,
                            call_kind,
                            target_kind,
                            source_location: self.loc(line),
                            resolved: true,
                        });
                    }
                }
            }
        }
        // 3. Inline `OracleClient::new(&env, &id).get_price(...)`
        else if let Some((target, target_kind, call_kind)) = extract_client_new(&node.receiver) {
            self.calls.push(DiscoveredCall {
                target_hint: target,
                function: method,
                call_kind,
                target_kind,
                source_location: self.loc(line),
                resolved: true,
            });
        }

        visit::visit_expr_method_call(self, node);
    }
}

impl CrateAstVisitor {
    fn register_fn_params(
        &mut self,
        inputs: &syn::punctuated::Punctuated<syn::FnArg, syn::token::Comma>,
    ) {
        for arg in inputs {
            if let syn::FnArg::Typed(pat_ty) = arg {
                if let Pat::Ident(pat_ident) = &*pat_ty.pat {
                    if let Some(info) = extract_client_type(&pat_ty.ty) {
                        self.local_clients.insert(pat_ident.ident.to_string(), info);
                    }
                }
            }
        }
    }

    fn handle_macro(&mut self, mac: &syn::Macro) {
        let is_contractimport = mac
            .path
            .segments
            .last()
            .map(|s| s.ident == "contractimport")
            .unwrap_or(false);
        if !is_contractimport {
            return;
        }
        let tokens = mac.tokens.to_string();
        // Extract file = ".../name.wasm"
        if let Some(start) = tokens.find('"') {
            if let Some(end) = tokens[start + 1..].find('"') {
                let path_str = &tokens[start + 1..start + 1 + end];
                let stem = Path::new(path_str)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("imported_contract")
                    .to_string();
                if let Some(mod_name) = &self.current_mod {
                    self.imports.insert(mod_name.clone(), stem.clone());
                    self.imports.insert(normalize_ident(mod_name), stem.clone());
                }
                self.imports.insert(self.crate_name.clone(), stem);
            }
        }
    }
}

fn extract_client_type(ty: &syn::Type) -> Option<(String, ContractKind, CallKind)> {
    match ty {
        syn::Type::Reference(r) => extract_client_type(&r.elem),
        syn::Type::Path(tp) => {
            let segments: Vec<String> = tp
                .path
                .segments
                .iter()
                .map(|s| s.ident.to_string())
                .collect();
            classify_client_segments(&segments)
        }
        _ => None,
    }
}

fn classify_client_segments(segments: &[String]) -> Option<(String, ContractKind, CallKind)> {
    let type_name = segments.last()?;
    if type_name == "Client" && segments.len() >= 2 {
        let mod_name = &segments[segments.len() - 2];
        if mod_name == "token" {
            return Some((
                "SAC (Token)".to_string(),
                ContractKind::StellarAssetContract,
                CallKind::SacToken,
            ));
        }
        return Some((
            mod_name.clone(),
            ContractKind::Contract,
            CallKind::ContractImportClient,
        ));
    }

    if type_name == "StellarAssetClient" || type_name == "TokenClient" {
        return Some((
            "SAC (Token)".to_string(),
            ContractKind::StellarAssetContract,
            CallKind::SacToken,
        ));
    }

    if type_name.ends_with("Client") {
        return Some((
            type_name.clone(),
            ContractKind::Contract,
            CallKind::ContractImportClient,
        ));
    }

    None
}

fn extract_client_new(expr: &Expr) -> Option<(String, ContractKind, CallKind)> {
    let Expr::Call(ExprCall { func, .. }) = expr else {
        return None;
    };
    let Expr::Path(path) = &**func else {
        return None;
    };
    let segments: Vec<String> = path
        .path
        .segments
        .iter()
        .map(|s| s.ident.to_string())
        .collect();
    if segments.last().map(|s| s.as_str()) != Some("new") || segments.len() < 2 {
        return None;
    }
    classify_client_segments(&segments[..segments.len() - 1])
}

fn extract_symbol_arg(expr: &Expr) -> Option<String> {
    let s = expr.to_token_stream().to_string();
    // Matches `Symbol::new(&env, "fn_name")` or `symbol_short!("fn_name")`
    if let Some(start) = s.find('"') {
        if let Some(end) = s[start + 1..].find('"') {
            return Some(s[start + 1..start + 1 + end].to_string());
        }
    }
    None
}

fn clean_expr_hint(raw: &str) -> String {
    raw.trim_start_matches('&')
        .trim()
        .replace(' ', "")
        .chars()
        .take(32)
        .collect()
}
