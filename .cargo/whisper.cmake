# Read by CMake after each project() of whisper.cpp; only changes what Visual C++ does.
# The `cmake` crate leaves its release build there without optimizations, and with the
# C library as a DLL. This one is fast, and uses the same library as the rest.
if(MSVC)
  foreach(lang C CXX)
    foreach(flags CMAKE_${lang}_FLAGS CMAKE_${lang}_FLAGS_RELEASE)
      string(REGEX REPLACE "(^| )[-/]M[DT]d?( |$)" " " ${flags} "${${flags}}")
    endforeach()
    string(APPEND CMAKE_${lang}_FLAGS_RELEASE " /O2 /Ob2 /DNDEBUG")
  endforeach()
  set(CMAKE_MSVC_RUNTIME_LIBRARY MultiThreaded)
  message(STATUS "whisper.cpp: ${CMAKE_CXX_FLAGS_RELEASE}")
endif()
