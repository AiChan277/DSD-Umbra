# Native libraries. Each is a static library with a pure C++20 public API in
# `include/umbra/*.hpp` that does not depend on cxx; the cxx shim lives in
# cpp/bridge and is compiled by crates/umbra-ffi/build.rs (ARCHITECTURE §4).

add_library(umbra_common STATIC common/src/dxgi_memory.cpp)
target_include_directories(umbra_common PUBLIC
  $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/common/include>
  $<INSTALL_INTERFACE:include>)
if(WIN32)
  target_link_libraries(umbra_common PUBLIC dxgi)
endif()

# ---------------------------------------------------------------- media_io
add_library(umbra_media_io STATIC
  media_io/src/media_io.cpp
  media_io/src/audio_reader.cpp
  media_io/src/codec_probe.cpp
  media_io/src/hw_device.cpp
  media_io/src/media_writer.cpp
  media_io/src/proxy_writer.cpp
  media_io/src/video_reader.cpp)
target_include_directories(umbra_media_io PUBLIC
  $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/media_io/include>
  $<INSTALL_INTERFACE:include>)
target_link_libraries(umbra_media_io PUBLIC umbra_common)
if(WIN32)
  target_link_libraries(umbra_media_io PRIVATE d3d12 d3d11)
endif()
if(UMBRA_WITH_FFMPEG)
  find_package(FFMPEG QUIET)
  if(FFMPEG_FOUND)
    target_include_directories(umbra_media_io PRIVATE ${FFMPEG_INCLUDE_DIRS})
    target_link_directories(umbra_media_io PRIVATE ${FFMPEG_LIBRARY_DIRS})
    target_link_libraries(umbra_media_io PRIVATE ${FFMPEG_LIBRARIES})
  else()
    find_package(PkgConfig REQUIRED)
    pkg_check_modules(FFMPEG REQUIRED IMPORTED_TARGET libavformat libavcodec libavutil libswscale libswresample)
    target_link_libraries(umbra_media_io PRIVATE PkgConfig::FFMPEG)
  endif()
  target_compile_definitions(umbra_media_io PRIVATE UMBRA_WITH_FFMPEG=1)
endif()

# ---------------------------------------------------------------- color_ocio
add_library(umbra_color_ocio STATIC
  color_ocio/src/cube_lut.cpp
  color_ocio/src/ocio_backend.cpp)
target_include_directories(umbra_color_ocio PUBLIC
  $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/color_ocio/include>
  $<INSTALL_INTERFACE:include>)
target_link_libraries(umbra_color_ocio PUBLIC umbra_common)
if(UMBRA_WITH_OCIO)
  find_package(OpenColorIO CONFIG REQUIRED)
  target_link_libraries(umbra_color_ocio PRIVATE OpenColorIO::OpenColorIO)
  target_compile_definitions(umbra_color_ocio PRIVATE UMBRA_WITH_OCIO=1)
endif()

# ---------------------------------------------------------------- model_3d
add_library(umbra_model_3d STATIC model_3d/src/model_3d.cpp)
target_include_directories(umbra_model_3d PUBLIC
  $<BUILD_INTERFACE:${CMAKE_CURRENT_SOURCE_DIR}/model_3d/include>
  $<INSTALL_INTERFACE:include>)
target_link_libraries(umbra_model_3d PUBLIC umbra_common)
if(UMBRA_WITH_ASSIMP)
  find_package(assimp CONFIG REQUIRED)
  target_link_libraries(umbra_model_3d PRIVATE assimp::assimp)
  target_compile_definitions(umbra_model_3d PRIVATE UMBRA_WITH_ASSIMP=1)
endif()
if(UMBRA_WITH_OZZ)
  find_package(ozz-animation CONFIG REQUIRED)
  target_link_libraries(umbra_model_3d PRIVATE ozz_animation ozz_base)
  target_compile_definitions(umbra_model_3d PRIVATE UMBRA_WITH_OZZ=1)
  find_library(UMBRA_OZZ_OFFLINE_LIB NAMES ozz_animation_offline HINTS ${CMAKE_PREFIX_PATH}/lib)
  if(UMBRA_OZZ_OFFLINE_LIB)
    target_link_libraries(umbra_model_3d PRIVATE "${UMBRA_OZZ_OFFLINE_LIB}")
    target_compile_definitions(umbra_model_3d PRIVATE UMBRA_WITH_OZZ_OFFLINE=1)
  endif()
endif()

install(TARGETS umbra_common umbra_media_io umbra_color_ocio umbra_model_3d ARCHIVE DESTINATION lib)
install(DIRECTORY common/include/ media_io/include/ color_ocio/include/ model_3d/include/ DESTINATION include)
