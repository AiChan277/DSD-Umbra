# DSD Umbra — native C++20 layer (media I/O, color management, 3D asset bridge).
#
# Two consumers:
#   1. crates/umbra-ffi/build.rs drives this file through the `cmake` crate
#      (UMBRA_BUILD_FOR_CARGO=ON) and links the installed static libraries.
#   2. Developers/CI configure it directly with CMakePresets.json to run the
#      native unit tests (BUILD_TESTING=ON) and clang-tidy.
cmake_minimum_required(VERSION 3.28)

# vcpkg manifest mode when the toolchain is available (optional backends only).
if(EXISTS "${CMAKE_CURRENT_SOURCE_DIR}/tools/vcpkg-overlays")
  list(PREPEND VCPKG_OVERLAY_PORTS "${CMAKE_CURRENT_SOURCE_DIR}/tools/vcpkg-overlays")
endif()
if(NOT DEFINED CMAKE_TOOLCHAIN_FILE AND DEFINED ENV{VCPKG_ROOT} AND (UMBRA_WITH_FFMPEG OR UMBRA_WITH_OCIO OR UMBRA_WITH_ASSIMP OR UMBRA_WITH_OZZ))
  set(CMAKE_TOOLCHAIN_FILE "$ENV{VCPKG_ROOT}/scripts/buildsystems/vcpkg.cmake" CACHE STRING "")
endif()

project(dsd_umbra_native VERSION 0.0.1 LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)
set(CMAKE_POSITION_INDEPENDENT_CODE ON)
# Rust links against the release dynamic CRT on MSVC in every profile: match it (HR-05).
set(CMAKE_MSVC_RUNTIME_LIBRARY "MultiThreadedDLL")

option(UMBRA_BUILD_FOR_CARGO "Built from crates/umbra-ffi/build.rs" OFF)
option(UMBRA_WITH_FFMPEG "Enable FFmpeg media backend (M2)" OFF)
option(UMBRA_WITH_OCIO "Enable OpenColorIO backend (M4)" OFF)
option(UMBRA_WITH_ASSIMP "Enable Assimp model import (M7)" OFF)
option(UMBRA_WITH_OZZ "Enable ozz-animation skeleton evaluation (M7)" OFF)
option(UMBRA_WARNINGS_AS_ERRORS "Treat warnings as errors" ON)

if(MSVC)
  add_compile_options(/W4 /permissive- /utf-8 /EHsc /Zc:__cplusplus)
  if(UMBRA_WARNINGS_AS_ERRORS)
    add_compile_options(/WX)
  endif()
else()
  add_compile_options(-Wall -Wextra -Wpedantic -Wconversion -Wno-sign-conversion)
  if(UMBRA_WARNINGS_AS_ERRORS)
    add_compile_options(-Werror)
  endif()
endif()

add_subdirectory(cpp)

if(BUILD_TESTING AND NOT UMBRA_BUILD_FOR_CARGO)
  enable_testing()
  add_subdirectory(tests/cpp)
endif()
