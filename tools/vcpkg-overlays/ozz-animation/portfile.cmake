vcpkg_from_github(
    OUT_SOURCE_PATH SOURCE_PATH
    REPO guillaumeblanc/ozz-animation
    REF "${VERSION}"
    SHA512 a7acfeb22850b19f9763e431b59131606db4068a40cf855cda3bd087984b776753bde7847481552c43e4ab8c5ba32886211f41a0f694130e2ed0ce73aa192f46
    HEAD_REF master
)

vcpkg_cmake_configure(
    SOURCE_PATH "${SOURCE_PATH}"
    OPTIONS
        -Dozz_build_tools=OFF
        -Dozz_build_fbx=OFF
        -Dozz_build_gltf=OFF
        -Dozz_build_data=OFF
        -Dozz_build_samples=OFF
        -Dozz_build_howtos=OFF
        -Dozz_build_tests=OFF
        -Dozz_build_postfix=OFF
        -Dozz_build_msvc_rt_dll=ON
)

vcpkg_cmake_install()

file(GLOB _rel_dlls "${CURRENT_PACKAGES_DIR}/lib/*.dll")
if(_rel_dlls)
    file(MAKE_DIRECTORY "${CURRENT_PACKAGES_DIR}/bin")
    file(COPY ${_rel_dlls} DESTINATION "${CURRENT_PACKAGES_DIR}/bin")
    file(REMOVE ${_rel_dlls})
endif()
file(GLOB _dbg_dlls "${CURRENT_PACKAGES_DIR}/debug/lib/*.dll")
if(_dbg_dlls)
    file(MAKE_DIRECTORY "${CURRENT_PACKAGES_DIR}/debug/bin")
    file(COPY ${_dbg_dlls} DESTINATION "${CURRENT_PACKAGES_DIR}/debug/bin")
    file(REMOVE ${_dbg_dlls})
endif()

file(REMOVE_RECURSE
    "${CURRENT_PACKAGES_DIR}/debug/include"
    "${CURRENT_PACKAGES_DIR}/debug/share"
)

configure_file(
    "${CMAKE_CURRENT_LIST_DIR}/ozz-animation-config.cmake"
    "${CURRENT_PACKAGES_DIR}/share/${PORT}/ozz-animation-config.cmake"
    COPYONLY
)

vcpkg_install_copyright(FILE_LIST "${SOURCE_PATH}/LICENSE.md")
