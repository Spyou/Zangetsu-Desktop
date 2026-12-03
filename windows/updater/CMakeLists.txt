# ZangetsuUpdater.exe: the small no-window program that applies a downloaded
# update after Zangetsu closes (see main.cpp). It is built with the app and
# installed next to Zangetsu.exe.
cmake_minimum_required(VERSION 3.22)

# WIN32 = a Windows program, so no console window ever opens.
add_executable(ZangetsuUpdater WIN32 "main.cpp")
target_compile_features(ZangetsuUpdater PRIVATE cxx_std_17)
target_compile_options(ZangetsuUpdater PRIVATE /W4 /EHsc)
target_compile_definitions(ZangetsuUpdater PRIVATE UNICODE _UNICODE)
# Static C runtime: it runs on its own, with nothing else to load.
set_property(TARGET ZangetsuUpdater PROPERTY
  MSVC_RUNTIME_LIBRARY "MultiThreaded$<$<CONFIG:Debug>:Debug>")
target_link_libraries(ZangetsuUpdater PRIVATE shell32.lib)
