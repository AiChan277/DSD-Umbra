get_filename_component(_OZZ_PREFIX "${CMAKE_CURRENT_LIST_DIR}/../.." ABSOLUTE)

if(NOT TARGET ozz_base)
    if(EXISTS "${_OZZ_PREFIX}/bin/ozz_base.dll" OR EXISTS "${_OZZ_PREFIX}/debug/bin/ozz_base.dll")
        add_library(ozz_base SHARED IMPORTED)
        add_library(ozz_animation SHARED IMPORTED)
        foreach(_cfg IN ITEMS RELEASE DEBUG)
            if(_cfg STREQUAL "DEBUG")
                set(_sub "/debug")
            else()
                set(_sub "")
            endif()
            if(EXISTS "${_OZZ_PREFIX}${_sub}/lib/ozz_base.lib")
                set_target_properties(ozz_base PROPERTIES
                    "IMPORTED_LOCATION_${_cfg}" "${_OZZ_PREFIX}${_sub}/bin/ozz_base.dll"
                    "IMPORTED_IMPLIB_${_cfg}" "${_OZZ_PREFIX}${_sub}/lib/ozz_base.lib"
                )
                set_target_properties(ozz_animation PROPERTIES
                    "IMPORTED_LOCATION_${_cfg}" "${_OZZ_PREFIX}${_sub}/bin/ozz_animation.dll"
                    "IMPORTED_IMPLIB_${_cfg}" "${_OZZ_PREFIX}${_sub}/lib/ozz_animation.lib"
                )
            endif()
        endforeach()
        set_target_properties(ozz_base PROPERTIES IMPORTED_CONFIGURATIONS "RELEASE;DEBUG")
        set_target_properties(ozz_animation PROPERTIES IMPORTED_CONFIGURATIONS "RELEASE;DEBUG")
        target_compile_definitions(ozz_base INTERFACE OZZ_USE_DYNAMIC_LINKING)
    else()
        add_library(ozz_base STATIC IMPORTED)
        add_library(ozz_animation STATIC IMPORTED)
        foreach(_cfg IN ITEMS RELEASE DEBUG)
            if(_cfg STREQUAL "DEBUG")
                set(_sub "/debug")
            else()
                set(_sub "")
            endif()
            if(EXISTS "${_OZZ_PREFIX}${_sub}/lib/ozz_base.lib")
                set_target_properties(ozz_base PROPERTIES
                    "IMPORTED_LOCATION_${_cfg}" "${_OZZ_PREFIX}${_sub}/lib/ozz_base.lib"
                )
                set_target_properties(ozz_animation PROPERTIES
                    "IMPORTED_LOCATION_${_cfg}" "${_OZZ_PREFIX}${_sub}/lib/ozz_animation.lib"
                )
            elseif(EXISTS "${_OZZ_PREFIX}${_sub}/lib/libozz_base.a")
                set_target_properties(ozz_base PROPERTIES
                    "IMPORTED_LOCATION_${_cfg}" "${_OZZ_PREFIX}${_sub}/lib/libozz_base.a"
                )
                set_target_properties(ozz_animation PROPERTIES
                    "IMPORTED_LOCATION_${_cfg}" "${_OZZ_PREFIX}${_sub}/lib/libozz_animation.a"
                )
            endif()
        endforeach()
        set_target_properties(ozz_base PROPERTIES IMPORTED_CONFIGURATIONS "RELEASE;DEBUG")
        set_target_properties(ozz_animation PROPERTIES IMPORTED_CONFIGURATIONS "RELEASE;DEBUG")
    endif()
    set_target_properties(ozz_base PROPERTIES INTERFACE_INCLUDE_DIRECTORIES "${_OZZ_PREFIX}/include")
    set_target_properties(ozz_animation PROPERTIES
        INTERFACE_INCLUDE_DIRECTORIES "${_OZZ_PREFIX}/include"
        INTERFACE_LINK_LIBRARIES ozz_base
    )
endif()

set(ozz-animation_FOUND TRUE)
