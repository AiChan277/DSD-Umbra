# DSD Umbra — native unit tests (CTest). Dependency-free harness so the gate runs
# without vcpkg; backend-specific tests are added when UMBRA_WITH_* is ON.
add_executable(umbra_native_tests
  test_main.cpp
  test_cube_lut.cpp
  test_ocio.cpp
  test_model3d.cpp
  test_backends.cpp
  test_dxgi_memory.cpp
)
target_link_libraries(umbra_native_tests PRIVATE umbra_common umbra_color_ocio umbra_media_io umbra_model_3d)
target_compile_features(umbra_native_tests PRIVATE cxx_std_20)
add_test(NAME umbra_native_tests COMMAND umbra_native_tests)
