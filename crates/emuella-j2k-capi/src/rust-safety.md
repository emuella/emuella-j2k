
Rust callers must uphold each unsafe export’s documented contract. The two
version queries remain callable from safe Rust.

```rust
use emuella_j2k_capi::*;
let _: u32 = emuella_j2k_abi_version();
let _: *const std::ffi::c_char = emuella_j2k_package_version();
```

Each pointer-dependent export requires an unsafe call site, independently.
The paired compile-only controls validate the same imports and arguments;
null arguments do not perform a useful operation.

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_decoder_create;
emuella_j2k_decoder_create(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_decoder_create;
// SAFETY: null pointers are accepted for destruction or rejected before access.
unsafe {
    emuella_j2k_decoder_create(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_decoder_create_indexed;
emuella_j2k_decoder_create_indexed(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_decoder_create_indexed;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_decoder_create_indexed(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_decoder_destroy;
emuella_j2k_decoder_destroy(std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_decoder_destroy;
// SAFETY: null pointers are accepted for destruction or rejected before access.
unsafe {
    emuella_j2k_decoder_destroy(std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_decoder_inspect;
emuella_j2k_decoder_inspect(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_decoder_inspect;
// SAFETY: null pointers are accepted for destruction or rejected before access.
unsafe {
    emuella_j2k_decoder_inspect(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_inspection_destroy;
emuella_j2k_inspection_destroy(std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_inspection_destroy;
// SAFETY: null pointers are accepted for destruction or rejected before access.
unsafe {
    emuella_j2k_inspection_destroy(std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_inspection_image_info;
emuella_j2k_inspection_image_info(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_inspection_image_info;
// SAFETY: null pointers are accepted for destruction or rejected before access.
unsafe {
    emuella_j2k_inspection_image_info(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_inspection_color_model;
emuella_j2k_inspection_color_model(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_inspection_color_model;
// SAFETY: null pointers are accepted for destruction or rejected before access.
unsafe {
    emuella_j2k_inspection_color_model(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_inspection_component_info;
emuella_j2k_inspection_component_info(std::ptr::null(), 0, std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_inspection_component_info;
// SAFETY: null pointers are accepted for destruction or rejected before access.
unsafe {
    emuella_j2k_inspection_component_info(std::ptr::null(), 0, std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_workspace_create;
emuella_j2k_workspace_create(std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_workspace_create;
// SAFETY: null pointers are accepted for destruction or rejected before access.
unsafe {
    emuella_j2k_workspace_create(std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_workspace_destroy;
emuella_j2k_workspace_destroy(std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_workspace_destroy;
// SAFETY: null pointers are accepted for destruction or rejected before access.
unsafe {
    emuella_j2k_workspace_destroy(std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_decode_component_region;
emuella_j2k_decode_component_region(std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_decode_component_region;
// SAFETY: null pointers are accepted for destruction or rejected before access.
unsafe {
    emuella_j2k_decode_component_region(std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_image_destroy;
emuella_j2k_image_destroy(std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_image_destroy;
// SAFETY: null pointers are accepted for destruction or rejected before access.
unsafe {
    emuella_j2k_image_destroy(std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_image_info;
emuella_j2k_image_info(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_image_info;
// SAFETY: null pointers are accepted for destruction or rejected before access.
unsafe {
    emuella_j2k_image_info(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_image_component_info;
emuella_j2k_image_component_info(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_image_component_info;
// SAFETY: null pointers are accepted for destruction or rejected before access.
unsafe {
    emuella_j2k_image_component_info(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_image_copy;
emuella_j2k_image_copy(std::ptr::null(), std::ptr::null_mut(), 0, 0, std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_image_copy;
// SAFETY: null pointers are accepted for destruction or rejected before access.
unsafe {
    emuella_j2k_image_copy(std::ptr::null(), std::ptr::null_mut(), 0, 0, std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_error_destroy;
emuella_j2k_error_destroy(std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_error_destroy;
// SAFETY: null pointers are accepted for destruction or rejected before access.
unsafe {
    emuella_j2k_error_destroy(std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_error_status;
emuella_j2k_error_status(std::ptr::null());
```
```no_run
use emuella_j2k_capi::emuella_j2k_error_status;
// SAFETY: null pointers are accepted for destruction or rejected before access.
unsafe {
    emuella_j2k_error_status(std::ptr::null());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_error_message_size;
emuella_j2k_error_message_size(std::ptr::null(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_error_message_size;
// SAFETY: null pointers are accepted for destruction or rejected before access.
unsafe {
    emuella_j2k_error_message_size(std::ptr::null(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_error_message_copy;
emuella_j2k_error_message_copy(std::ptr::null(), std::ptr::null_mut(), 0);
```
```no_run
use emuella_j2k_capi::emuella_j2k_error_message_copy;
// SAFETY: null pointers are accepted for destruction or rejected before access.
unsafe {
    emuella_j2k_error_message_copy(std::ptr::null(), std::ptr::null_mut(), 0);
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_decode_components_region;
emuella_j2k_decode_components_region(std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_decode_components_region;
// SAFETY: Null pointers are rejected before access.
unsafe { emuella_j2k_decode_components_region(std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut()); }
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_image_component_info_at;
emuella_j2k_image_component_info_at(std::ptr::null(), 0, std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_image_component_info_at;
// SAFETY: Null pointers are rejected before access.
unsafe { emuella_j2k_image_component_info_at(std::ptr::null(), 0, std::ptr::null_mut(), std::ptr::null_mut()); }
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_image_copy_component;
emuella_j2k_image_copy_component(std::ptr::null(), 0, std::ptr::null_mut(), 0, 0, std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_image_copy_component;
// SAFETY: Null pointers are rejected before access.
unsafe { emuella_j2k_image_copy_component(std::ptr::null(), 0, std::ptr::null_mut(), 0, 0, std::ptr::null_mut()); }
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_image_decode_work;
emuella_j2k_image_decode_work(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_image_decode_work;
// SAFETY: Null pointers are rejected before access.
unsafe { emuella_j2k_image_decode_work(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut()); }
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_general_decoder_create;
emuella_j2k_general_decoder_create(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_general_decoder_create;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_general_decoder_create(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_general_decoder_destroy;
emuella_j2k_general_decoder_destroy(std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_general_decoder_destroy;
// SAFETY: null pointers are accepted for destruction or rejected before access.
unsafe {
    emuella_j2k_general_decoder_destroy(std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_general_decoder_describe;
emuella_j2k_general_decoder_describe(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_general_decoder_describe;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_general_decoder_describe(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_general_decode;
emuella_j2k_general_decode(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_general_decode;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_general_decode(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_general_decode_with_work;
emuella_j2k_general_decode_with_work(std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_general_decode_with_work;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_general_decode_with_work(std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_container_decoder_create;
emuella_j2k_container_decoder_create(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_container_decoder_create;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_container_decoder_create(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_container_decoder_destroy;
emuella_j2k_container_decoder_destroy(std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_container_decoder_destroy;
// SAFETY: null pointers are accepted for destruction or rejected before access.
unsafe {
    emuella_j2k_container_decoder_destroy(std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_container_decoder_info;
emuella_j2k_container_decoder_info(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_container_decoder_info;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_container_decoder_info(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_container_decoder_file_type;
emuella_j2k_container_decoder_file_type(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_container_decoder_file_type;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_container_decoder_file_type(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_container_decoder_copy_compatible_brands;
emuella_j2k_container_decoder_copy_compatible_brands(std::ptr::null(), std::ptr::null_mut(), 0, std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_container_decoder_copy_compatible_brands;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_container_decoder_copy_compatible_brands(std::ptr::null(), std::ptr::null_mut(), 0, std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_container_decoder_rendered_shape;
emuella_j2k_container_decoder_rendered_shape(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_container_decoder_rendered_shape;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_container_decoder_rendered_shape(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_container_decoder_describe;
emuella_j2k_container_decoder_describe(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_container_decoder_describe;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_container_decoder_describe(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_container_decoder_describe_rendered;
emuella_j2k_container_decoder_describe_rendered(std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_container_decoder_describe_rendered;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_container_decoder_describe_rendered(std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_container_decode;
emuella_j2k_container_decode(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_container_decode;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_container_decode(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_image_color_model;
emuella_j2k_image_color_model(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_image_color_model;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_image_color_model(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_error_unsupported_feature;
emuella_j2k_error_unsupported_feature(std::ptr::null(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_error_unsupported_feature;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_error_unsupported_feature(std::ptr::null(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_error_allocation_failed;
emuella_j2k_error_allocation_failed(std::ptr::null(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_error_allocation_failed;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_error_allocation_failed(std::ptr::null(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_encode_requirements;
emuella_j2k_encode_requirements(std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_encode_requirements;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_encode_requirements(std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_encode;
emuella_j2k_encode(std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_encode;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_encode(std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_wrap_codestream;
emuella_j2k_wrap_codestream(std::ptr::null(), 0, std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_wrap_codestream;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_wrap_codestream(std::ptr::null(), 0, std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_encoded_size;
emuella_j2k_encoded_size(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_encoded_size;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_encoded_size(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_encode_sub_band_gains;
emuella_j2k_encode_sub_band_gains(std::ptr::null(), std::ptr::null_mut(), 0, std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_encode_sub_band_gains;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_encode_sub_band_gains(std::ptr::null(), std::ptr::null_mut(), 0, std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_encode_component_depths;
emuella_j2k_encode_component_depths(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), 0, std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_encode_component_depths;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_encode_component_depths(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), 0, std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_encode_decorrelation;
emuella_j2k_encode_decorrelation(std::ptr::null(), std::ptr::null(), std::ptr::null(), 0, 0, std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), 0, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_encode_decorrelation;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_encode_decorrelation(std::ptr::null(), std::ptr::null(), std::ptr::null(), 0, 0, std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), 0, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_encoded_copy;
emuella_j2k_encoded_copy(std::ptr::null(), std::ptr::null_mut(), 0, std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_encoded_copy;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_encoded_copy(std::ptr::null(), std::ptr::null_mut(), 0, std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_encoded_write;
emuella_j2k_encoded_write(std::ptr::null(), std::ptr::null(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_encoded_write;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_encoded_write(std::ptr::null(), std::ptr::null(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_encoded_destroy;
emuella_j2k_encoded_destroy(std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_encoded_destroy;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_encoded_destroy(std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_cancel_create;
emuella_j2k_cancel_create(std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_cancel_create;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_cancel_create(std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_cancel_request;
emuella_j2k_cancel_request(std::ptr::null());
```
```no_run
use emuella_j2k_capi::emuella_j2k_cancel_request;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_cancel_request(std::ptr::null());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_cancel_reset;
emuella_j2k_cancel_reset(std::ptr::null());
```
```no_run
use emuella_j2k_capi::emuella_j2k_cancel_reset;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_cancel_reset(std::ptr::null());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_cancel_destroy;
emuella_j2k_cancel_destroy(std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_cancel_destroy;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_cancel_destroy(std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_general_decode_cancellable;
emuella_j2k_general_decode_cancellable(std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_general_decode_cancellable;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_general_decode_cancellable(std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_container_decoder_create_positioned;
emuella_j2k_container_decoder_create_positioned(std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_container_decoder_create_positioned;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_container_decoder_create_positioned(std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_container_decoder_rendered_shape_with;
emuella_j2k_container_decoder_rendered_shape_with(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_container_decoder_rendered_shape_with;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_container_decoder_rendered_shape_with(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_container_decode_with;
emuella_j2k_container_decode_with(std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_container_decode_with;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_container_decode_with(std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_file_metadata_read;
emuella_j2k_file_metadata_read(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_file_metadata_read;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_file_metadata_read(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_file_metadata_count;
emuella_j2k_file_metadata_count(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_file_metadata_count;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_file_metadata_count(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_file_metadata_info;
emuella_j2k_file_metadata_info(std::ptr::null(), 0, std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_file_metadata_info;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_file_metadata_info(std::ptr::null(), 0, std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_file_metadata_copy_data;
emuella_j2k_file_metadata_copy_data(std::ptr::null(), 0, std::ptr::null_mut(), 0, std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_file_metadata_copy_data;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_file_metadata_copy_data(std::ptr::null(), 0, std::ptr::null_mut(), 0, std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_file_metadata_copy_ids;
emuella_j2k_file_metadata_copy_ids(std::ptr::null(), 0, std::ptr::null_mut(), 0, std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_file_metadata_copy_ids;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_file_metadata_copy_ids(std::ptr::null(), 0, std::ptr::null_mut(), 0, std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_file_metadata_destroy;
emuella_j2k_file_metadata_destroy(std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_file_metadata_destroy;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_file_metadata_destroy(std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_file_icc_profiles_read;
emuella_j2k_file_icc_profiles_read(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_file_icc_profiles_read;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_file_icc_profiles_read(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_file_icc_profiles_count;
emuella_j2k_file_icc_profiles_count(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_file_icc_profiles_count;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_file_icc_profiles_count(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_file_icc_profiles_info;
emuella_j2k_file_icc_profiles_info(std::ptr::null(), 0, std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_file_icc_profiles_info;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_file_icc_profiles_info(std::ptr::null(), 0, std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_file_icc_profiles_copy_data;
emuella_j2k_file_icc_profiles_copy_data(std::ptr::null(), 0, std::ptr::null_mut(), 0, std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_file_icc_profiles_copy_data;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_file_icc_profiles_copy_data(std::ptr::null(), 0, std::ptr::null_mut(), 0, std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_file_icc_profiles_destroy;
emuella_j2k_file_icc_profiles_destroy(std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_file_icc_profiles_destroy;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_file_icc_profiles_destroy(std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_encode_step_derived_for_size;
emuella_j2k_encode_step_derived_for_size(0.5, 8, 5, std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_encode_step_derived_for_size;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_encode_step_derived_for_size(0.5, 8, 5, std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_encode_cancellable;
emuella_j2k_encode_cancellable(std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_encode_cancellable;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_encode_cancellable(std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_file_create_positioned;
emuella_j2k_jpx_file_create_positioned(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_file_create_positioned;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_file_create_positioned(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_file_info;
emuella_j2k_jpx_file_info(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_file_info;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_file_info(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_file_departure;
emuella_j2k_jpx_file_departure(std::ptr::null(), 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_file_departure;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_file_departure(std::ptr::null(), 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_file_copy_departure_message;
emuella_j2k_jpx_file_copy_departure_message(std::ptr::null(), 0, std::ptr::null_mut(), 0, std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_file_copy_departure_message;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_file_copy_departure_message(std::ptr::null(), 0, std::ptr::null_mut(), 0, std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_file_copy_compatible_brands;
emuella_j2k_jpx_file_copy_compatible_brands(std::ptr::null(), std::ptr::null_mut(), 0, std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_file_copy_compatible_brands;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_file_copy_compatible_brands(std::ptr::null(), std::ptr::null_mut(), 0, std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_file_requirement;
emuella_j2k_jpx_file_requirement(std::ptr::null(), 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_file_requirement;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_file_requirement(std::ptr::null(), 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_file_data_reference;
emuella_j2k_jpx_file_data_reference(std::ptr::null(), 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_file_data_reference;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_file_data_reference(std::ptr::null(), 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_file_copy_data_reference;
emuella_j2k_jpx_file_copy_data_reference(std::ptr::null(), 0, std::ptr::null_mut(), 0, std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_file_copy_data_reference;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_file_copy_data_reference(std::ptr::null(), 0, std::ptr::null_mut(), 0, std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_file_extension;
emuella_j2k_jpx_file_extension(std::ptr::null(), 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_file_extension;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_file_extension(std::ptr::null(), 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_file_group;
emuella_j2k_jpx_file_group(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_file_group;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_file_group(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_file_instruction_set;
emuella_j2k_jpx_file_instruction_set(std::ptr::null(), 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_file_instruction_set;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_file_instruction_set(std::ptr::null(), 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_file_copy_reserved_message;
emuella_j2k_jpx_file_copy_reserved_message(std::ptr::null(), 0, std::ptr::null_mut(), 0, std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_file_copy_reserved_message;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_file_copy_reserved_message(std::ptr::null(), 0, std::ptr::null_mut(), 0, std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_file_instruction;
emuella_j2k_jpx_file_instruction(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_file_instruction;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_file_instruction(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_file_codestream;
emuella_j2k_jpx_file_codestream(std::ptr::null(), 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_file_codestream;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_file_codestream(std::ptr::null(), 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_file_fragment;
emuella_j2k_jpx_file_fragment(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_file_fragment;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_file_fragment(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_file_component_format;
emuella_j2k_jpx_file_component_format(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_file_component_format;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_file_component_format(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_file_palette_column;
emuella_j2k_jpx_file_palette_column(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_file_palette_column;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_file_palette_column(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_file_copy_palette;
emuella_j2k_jpx_file_copy_palette(std::ptr::null(), 0, std::ptr::null_mut(), 0, std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_file_copy_palette;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_file_copy_palette(std::ptr::null(), 0, std::ptr::null_mut(), 0, std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_file_component_mapping;
emuella_j2k_jpx_file_component_mapping(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_file_component_mapping;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_file_component_mapping(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_file_layer;
emuella_j2k_jpx_file_layer(std::ptr::null(), 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_file_layer;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_file_layer(std::ptr::null(), 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_file_layer_codestream;
emuella_j2k_jpx_file_layer_codestream(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_file_layer_codestream;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_file_layer_codestream(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_file_color;
emuella_j2k_jpx_file_color(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_file_color;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_file_color(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_file_copy_color;
emuella_j2k_jpx_file_copy_color(std::ptr::null(), 0, 0, std::ptr::null_mut(), 0, std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_file_copy_color;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_file_copy_color(std::ptr::null(), 0, 0, std::ptr::null_mut(), 0, std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_file_channel_definition;
emuella_j2k_jpx_file_channel_definition(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_file_channel_definition;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_file_channel_definition(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_file_copy_chroma_key;
emuella_j2k_jpx_file_copy_chroma_key(std::ptr::null(), 0, std::ptr::null_mut(), 0, std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_file_copy_chroma_key;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_file_copy_chroma_key(std::ptr::null(), 0, std::ptr::null_mut(), 0, std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_file_registration;
emuella_j2k_jpx_file_registration(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_file_registration;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_file_registration(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_file_pixel_format;
emuella_j2k_jpx_file_pixel_format(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_file_pixel_format;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_file_pixel_format(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_file_metadata;
emuella_j2k_jpx_file_metadata(std::ptr::null(), 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_file_metadata;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_file_metadata(std::ptr::null(), 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_file_copy_metadata;
emuella_j2k_jpx_file_copy_metadata(std::ptr::null(), 0, 0, std::ptr::null_mut(), 0, std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_file_copy_metadata;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_file_copy_metadata(std::ptr::null(), 0, 0, std::ptr::null_mut(), 0, std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_file_entities;
emuella_j2k_jpx_file_entities(std::ptr::null(), 0, 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_file_entities;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_file_entities(std::ptr::null(), 0, 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_file_destroy;
emuella_j2k_jpx_file_destroy(std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_file_destroy;
// SAFETY: null pointers are accepted for destruction.
unsafe {
    emuella_j2k_jpx_file_destroy(std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_file_read_codestream;
emuella_j2k_jpx_file_read_codestream(std::ptr::null(), 0, std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_file_read_codestream;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_file_read_codestream(std::ptr::null(), 0, std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_file_decode_layer;
emuella_j2k_jpx_file_decode_layer(std::ptr::null(), 0, std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_file_decode_layer;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_file_decode_layer(std::ptr::null(), 0, std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_frames_create;
emuella_j2k_jpx_frames_create(std::ptr::null(), 0, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_frames_create;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_frames_create(std::ptr::null(), 0, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_frames_next;
emuella_j2k_jpx_frames_next(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_frames_next;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_frames_next(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_frames_destroy;
emuella_j2k_jpx_frames_destroy(std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_frames_destroy;
// SAFETY: null pointers are accepted for destruction.
unsafe {
    emuella_j2k_jpx_frames_destroy(std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_jpx_write;
emuella_j2k_jpx_write(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_jpx_write;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_jpx_write(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_mj2_movie_create_positioned;
emuella_j2k_mj2_movie_create_positioned(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_mj2_movie_create_positioned;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_mj2_movie_create_positioned(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_mj2_movie_info;
emuella_j2k_mj2_movie_info(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_mj2_movie_info;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_mj2_movie_info(std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_mj2_movie_copy_compatible_brands;
emuella_j2k_mj2_movie_copy_compatible_brands(std::ptr::null(), std::ptr::null_mut(), 0, std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_mj2_movie_copy_compatible_brands;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_mj2_movie_copy_compatible_brands(std::ptr::null(), std::ptr::null_mut(), 0, std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_mj2_movie_track;
emuella_j2k_mj2_movie_track(std::ptr::null(), 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_mj2_movie_track;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_mj2_movie_track(std::ptr::null(), 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_mj2_movie_edit;
emuella_j2k_mj2_movie_edit(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_mj2_movie_edit;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_mj2_movie_edit(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_mj2_movie_description;
emuella_j2k_mj2_movie_description(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_mj2_movie_description;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_mj2_movie_description(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_mj2_movie_copy_description_data;
emuella_j2k_mj2_movie_copy_description_data(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), 0, std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_mj2_movie_copy_description_data;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_mj2_movie_copy_description_data(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), 0, std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_mj2_movie_sample;
emuella_j2k_mj2_movie_sample(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_mj2_movie_sample;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_mj2_movie_sample(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_mj2_movie_copy_samples;
emuella_j2k_mj2_movie_copy_samples(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), 0, std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_mj2_movie_copy_samples;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_mj2_movie_copy_samples(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), 0, std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_mj2_movie_sample_at;
emuella_j2k_mj2_movie_sample_at(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_mj2_movie_sample_at;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_mj2_movie_sample_at(std::ptr::null(), 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_mj2_movie_decode;
emuella_j2k_mj2_movie_decode(std::ptr::null(), 0, 0, 0, std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_mj2_movie_decode;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_mj2_movie_decode(std::ptr::null(), 0, 0, 0, std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_mj2_movie_destroy;
emuella_j2k_mj2_movie_destroy(std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_mj2_movie_destroy;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_mj2_movie_destroy(std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_mj2_writer_create;
emuella_j2k_mj2_writer_create(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_mj2_writer_create;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_mj2_writer_create(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_mj2_writer_add_video_track;
emuella_j2k_mj2_writer_add_video_track(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_mj2_writer_add_video_track;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_mj2_writer_add_video_track(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_mj2_writer_add_audio_track;
emuella_j2k_mj2_writer_add_audio_track(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_mj2_writer_add_audio_track;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_mj2_writer_add_audio_track(std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_mj2_writer_write_frame;
emuella_j2k_mj2_writer_write_frame(std::ptr::null(), std::ptr::null(), 0, std::ptr::null(), 0, 0, std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_mj2_writer_write_frame;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_mj2_writer_write_frame(std::ptr::null(), std::ptr::null(), 0, std::ptr::null(), 0, 0, std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_mj2_writer_encode_frame;
emuella_j2k_mj2_writer_encode_frame(std::ptr::null(), std::ptr::null(), 0, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), 0, std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_mj2_writer_encode_frame;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_mj2_writer_encode_frame(std::ptr::null(), std::ptr::null(), 0, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), 0, std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_mj2_writer_write_audio;
emuella_j2k_mj2_writer_write_audio(std::ptr::null(), std::ptr::null(), 0, std::ptr::null(), 0, std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_mj2_writer_write_audio;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_mj2_writer_write_audio(std::ptr::null(), std::ptr::null(), 0, std::ptr::null(), 0, std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_mj2_writer_set_edits;
emuella_j2k_mj2_writer_set_edits(std::ptr::null(), 0, std::ptr::null(), 0, std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_mj2_writer_set_edits;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_mj2_writer_set_edits(std::ptr::null(), 0, std::ptr::null(), 0, std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_mj2_writer_finish;
emuella_j2k_mj2_writer_finish(std::ptr::null(), std::ptr::null(), std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_mj2_writer_finish;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_mj2_writer_finish(std::ptr::null(), std::ptr::null(), std::ptr::null_mut());
}
```

```compile_fail,E0133
use emuella_j2k_capi::emuella_j2k_mj2_writer_destroy;
emuella_j2k_mj2_writer_destroy(std::ptr::null_mut());
```
```no_run
use emuella_j2k_capi::emuella_j2k_mj2_writer_destroy;
// SAFETY: null pointers are rejected before access.
unsafe {
    emuella_j2k_mj2_writer_destroy(std::ptr::null_mut());
}
```
