/* tslint:disable */
/* eslint-disable */

/**
 * JS-facing handle owning a boxed [`Gizmo`] and zero or more named WebGPU canvas views.
 * All view-specific configuration, input, and dirty-checked state patches flow through
 * the open `configure_view` / `view_input` / `poll_view` / `view_buffer_f32` protocol.
 */
export class GizmoHandle {
    private constructor();
    free(): void;
    [Symbol.dispose](): void;
    action(name: string): void;
    /**
     * Attach an additional named WebGPU canvas view sharing the same simulation and GPU device.
     */
    add_canvas(view_id: string, canvas: HTMLCanvasElement): Promise<void>;
    capabilities_json(): string | undefined;
    configure_view(view_id: string, config: string): string | undefined;
    /**
     * Advance the simulation once (`step` + optional `step_gpu`) and render all attached WebGPU views.
     */
    frame(dt: number): void;
    get_ui_value(name: string): number | undefined;
    load_config(json: string): void;
    max_texture_dimension(): number;
    poll_view(view_id: string, force: boolean): string | undefined;
    resize_view(view_id: string, width: number, height: number): void;
    set_ui_value(name: string, value: number): void;
    view_buffer_f32(view_id: string, channel: string): Float32Array | undefined;
    view_input(view_id: string, input_json: string): void;
}

export function package_contract(): number;

export function package_create(id: string, doc: string, assets: Map<any, any>): GizmoHandle;

export function package_create_gpu(id: string, doc: string, files: Map<any, any>, view_id: string, canvas: HTMLCanvasElement): Promise<any>;

export function package_draw(id: string, name: string, value: string): string;

export function package_editors(): string;

export function package_example(id: string, example: string): string | undefined;

export function package_generate(id: string, doc: string, assets: Map<any, any>): Map<any, any>;

export function package_interface(id: string, doc: string, assets: Map<any, any>): string;

export function package_manifests(): string;

export function package_resolve(id: string, doc: string, assets: Map<any, any>): string;

export function package_validate(id: string, doc: string, assets: Map<any, any>): string;

export function package_views(id: string): string | undefined;

export type InitInput = RequestInfo | URL | Response | BufferSource | WebAssembly.Module;

export interface InitOutput {
    readonly memory: WebAssembly.Memory;
    readonly __wbg_gizmohandle_free: (a: number, b: number) => void;
    readonly gizmohandle_action: (a: number, b: number, c: number) => void;
    readonly gizmohandle_add_canvas: (a: number, b: number, c: number, d: any) => any;
    readonly gizmohandle_capabilities_json: (a: number) => [number, number];
    readonly gizmohandle_configure_view: (a: number, b: number, c: number, d: number, e: number) => [number, number, number, number];
    readonly gizmohandle_frame: (a: number, b: number) => [number, number];
    readonly gizmohandle_get_ui_value: (a: number, b: number, c: number) => number;
    readonly gizmohandle_load_config: (a: number, b: number, c: number) => [number, number];
    readonly gizmohandle_max_texture_dimension: (a: number) => number;
    readonly gizmohandle_poll_view: (a: number, b: number, c: number, d: number) => [number, number];
    readonly gizmohandle_resize_view: (a: number, b: number, c: number, d: number, e: number) => void;
    readonly gizmohandle_set_ui_value: (a: number, b: number, c: number, d: number) => void;
    readonly gizmohandle_view_buffer_f32: (a: number, b: number, c: number, d: number, e: number) => any;
    readonly gizmohandle_view_input: (a: number, b: number, c: number, d: number, e: number) => void;
    readonly package_contract: () => number;
    readonly package_create: (a: number, b: number, c: number, d: number, e: any) => [number, number, number];
    readonly package_create_gpu: (a: number, b: number, c: number, d: number, e: any, f: number, g: number, h: any) => any;
    readonly package_draw: (a: number, b: number, c: number, d: number, e: number, f: number) => [number, number, number, number];
    readonly package_editors: () => [number, number];
    readonly package_example: (a: number, b: number, c: number, d: number) => [number, number];
    readonly package_generate: (a: number, b: number, c: number, d: number, e: any) => [number, number, number];
    readonly package_interface: (a: number, b: number, c: number, d: number, e: any) => [number, number, number, number];
    readonly package_manifests: () => [number, number];
    readonly package_resolve: (a: number, b: number, c: number, d: number, e: any) => [number, number, number, number];
    readonly package_validate: (a: number, b: number, c: number, d: number, e: any) => [number, number];
    readonly package_views: (a: number, b: number) => [number, number];
    readonly wasm_bindgen_13bc5df24d5ac506___convert__closures_____invoke___js_sys_4def712f150750da___Function_fn_wasm_bindgen_13bc5df24d5ac506___JsValue_____wasm_bindgen_13bc5df24d5ac506___sys__Undefined___js_sys_4def712f150750da___Function_fn_wasm_bindgen_13bc5df24d5ac506___JsValue_____wasm_bindgen_13bc5df24d5ac506___sys__Undefined_______true_: (a: number, b: number, c: any, d: any) => void;
    readonly wasm_bindgen_13bc5df24d5ac506___convert__closures_____invoke___js_sys_4def712f150750da___Function_fn_wasm_bindgen_13bc5df24d5ac506___JsValue_____wasm_bindgen_13bc5df24d5ac506___sys__Undefined___js_sys_4def712f150750da___Function_fn_wasm_bindgen_13bc5df24d5ac506___JsValue_____wasm_bindgen_13bc5df24d5ac506___sys__Undefined_______true__26: (a: number, b: number, c: any, d: any) => void;
    readonly wasm_bindgen_13bc5df24d5ac506___convert__closures_____invoke___wasm_bindgen_13bc5df24d5ac506___JsValue__core_ed718c3d60ebd546___result__Result_____wasm_bindgen_13bc5df24d5ac506___JsError___true_: (a: number, b: number, c: any) => [number, number];
    readonly __wbindgen_malloc: (a: number, b: number) => number;
    readonly __wbindgen_realloc: (a: number, b: number, c: number, d: number) => number;
    readonly __wbindgen_free: (a: number, b: number, c: number) => void;
    readonly __wbindgen_exn_store: (a: number) => void;
    readonly __externref_table_alloc: () => number;
    readonly __wbindgen_externrefs: WebAssembly.Table;
    readonly __wbindgen_destroy_closure: (a: number, b: number) => void;
    readonly __externref_table_dealloc: (a: number) => void;
    readonly __wbindgen_start: () => void;
}

export type SyncInitInput = BufferSource | WebAssembly.Module;

/**
 * Instantiates the given `module`, which can either be bytes or
 * a precompiled `WebAssembly.Module`.
 *
 * @param {{ module: SyncInitInput }} module - Passing `SyncInitInput` directly is deprecated.
 *
 * @returns {InitOutput}
 */
export function initSync(module: { module: SyncInitInput } | SyncInitInput): InitOutput;

/**
 * If `module_or_path` is {RequestInfo} or {URL}, makes a request and
 * for everything else, calls `WebAssembly.instantiate` directly.
 *
 * @param {{ module_or_path: InitInput | Promise<InitInput> }} module_or_path - Passing `InitInput` directly is deprecated.
 *
 * @returns {Promise<InitOutput>}
 */
export default function __wbg_init (module_or_path?: { module_or_path: InitInput | Promise<InitInput> } | InitInput | Promise<InitInput>): Promise<InitOutput>;
