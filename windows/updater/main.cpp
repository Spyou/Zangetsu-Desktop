// ZangetsuUpdater.exe: puts a downloaded Zangetsu update in place, with no
// window and no console, the way Spotify / Discord update themselves.
//
// Zangetsu copies this program into its update folder, starts it and closes.
// This program then:
//   1. waits for Zangetsu to close (by its process id),
//   2. installed copy: runs the downloaded installer silently (Windows shows
//      its one administrator prompt; the installer reopens Zangetsu), or
//      portable copy: unpacks the downloaded zip and copies it over the app
//      folder (the helper tools run hidden),
//   3. starts Zangetsu again.
// Every step is written to update.log in the update folder.
//
// Usage: ZangetsuUpdater.exe --pid <id> --file <update> --app <dir> --work <dir>

#include <windows.h>
#include <shellapi.h>

#include <cstdio>
#include <filesystem>
#include <string>
#include <system_error>

namespace {

// Options passed by Zangetsu.
struct Options {
  DWORD pid = 0;
  std::wstring file;  // the downloaded -setup.exe or .zip
  std::wstring app;   // the Zangetsu folder to update
  std::wstring work;  // the update folder (log, unpacked files)
};

// Path of update.log, set once the options are read.
std::wstring g_log_path;

// Adds one line to update.log (best effort; never stops the update).
void Log(const std::wstring& line) {
  if (g_log_path.empty()) return;
  FILE* f = nullptr;
  if (_wfopen_s(&f, g_log_path.c_str(), L"a, ccs=UTF-8") != 0 || !f) return;
  SYSTEMTIME t;
  GetLocalTime(&t);
  fwprintf(f, L"%02d:%02d:%02d %s\n", t.wHour, t.wMinute, t.wSecond,
           line.c_str());
  fclose(f);
}

// True when [text] ends with [suffix], ignoring case.
bool EndsWithNoCase(const std::wstring& text, const std::wstring& suffix) {
  if (text.size() < suffix.size()) return false;
  return _wcsicmp(text.c_str() + text.size() - suffix.size(),
                  suffix.c_str()) == 0;
}

// Reads --pid / --file / --app / --work from the command line.
bool ReadOptions(Options& o) {
  int argc = 0;
  LPWSTR* argv = CommandLineToArgvW(GetCommandLineW(), &argc);
  if (!argv) return false;
  for (int i = 1; i + 1 < argc; i += 2) {
    const std::wstring key = argv[i];
    const std::wstring value = argv[i + 1];
    if (key == L"--pid") o.pid = static_cast<DWORD>(_wtoi(value.c_str()));
    if (key == L"--file") o.file = value;
    if (key == L"--app") o.app = value;
    if (key == L"--work") o.work = value;
  }
  LocalFree(argv);
  return !o.file.empty() && !o.app.empty() && !o.work.empty();
}

// Waits (up to 2 minutes) for the old Zangetsu to close, so its files are
// free to replace.
void WaitForApp(DWORD pid) {
  if (pid == 0) return;
  HANDLE process = OpenProcess(SYNCHRONIZE, FALSE, pid);
  if (process) {
    WaitForSingleObject(process, 120000);
    CloseHandle(process);
  }
  // A moment for Windows to release the closed app's files.
  Sleep(700);
}

// Runs a command-line tool hidden (no console window) and returns its exit
// code, or -1 when it could not start.
int RunHidden(const std::wstring& command_line) {
  STARTUPINFOW si{};
  si.cb = sizeof(si);
  PROCESS_INFORMATION pi{};
  std::wstring cmd = command_line;  // CreateProcessW may edit the buffer.
  if (!CreateProcessW(nullptr, cmd.data(), nullptr, nullptr, FALSE,
                      CREATE_NO_WINDOW, nullptr, nullptr, &si, &pi)) {
    return -1;
  }
  WaitForSingleObject(pi.hProcess, INFINITE);
  DWORD code = 0;
  GetExitCodeProcess(pi.hProcess, &code);
  CloseHandle(pi.hThread);
  CloseHandle(pi.hProcess);
  return static_cast<int>(code);
}

// Folder of a Windows tool (System32), so the real tar / robocopy are used.
std::wstring SystemTool(const wchar_t* exe) {
  wchar_t dir[MAX_PATH];
  const UINT n = GetSystemDirectoryW(dir, MAX_PATH);
  return std::wstring(dir, n) + L"\\" + exe;
}

// Starts Zangetsu from [app].
void StartZangetsu(const std::wstring& app) {
  const std::wstring exe = app + L"\\Zangetsu.exe";
  STARTUPINFOW si{};
  si.cb = sizeof(si);
  PROCESS_INFORMATION pi{};
  std::wstring cmd = L"\"" + exe + L"\"";
  if (CreateProcessW(exe.c_str(), cmd.data(), nullptr, nullptr, FALSE, 0,
                     nullptr, app.c_str(), &si, &pi)) {
    CloseHandle(pi.hThread);
    CloseHandle(pi.hProcess);
    Log(L"Started Zangetsu.");
  } else {
    Log(L"Could not start Zangetsu (error " + std::to_wstring(GetLastError()) +
        L").");
  }
}

// Installed copy: runs the installer silently. "runas"-capable ShellExecute
// lets Windows show its administrator prompt; /RELAUNCH makes the installer
// open Zangetsu when it is done. Returns false when it did not run (for
// example the prompt was declined), so the old version is reopened instead.
bool RunInstaller(const Options& o) {
  SHELLEXECUTEINFOW info{};
  info.cbSize = sizeof(info);
  info.fMask = SEE_MASK_NOASYNC;
  info.lpVerb = L"open";
  info.lpFile = o.file.c_str();
  info.lpParameters =
      L"/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /CLOSEAPPLICATIONS /RELAUNCH";
  info.nShow = SW_SHOWNORMAL;
  if (!ShellExecuteExW(&info)) {
    Log(L"Installer did not start (error " + std::to_wstring(GetLastError()) +
        L").");
    return false;
  }
  Log(L"Installer started.");
  return true;
}

// Portable copy: unpacks the zip and copies it over the app folder.
bool ApplyZip(const Options& o) {
  namespace fs = std::filesystem;
  std::error_code ec;
  const fs::path unpacked = fs::path(o.work) / L"unpacked";
  fs::remove_all(unpacked, ec);
  fs::create_directories(unpacked, ec);

  // Windows' own tar unpacks zip files.
  const int tar = RunHidden(L"\"" + SystemTool(L"tar.exe") + L"\" -xf \"" +
                            o.file + L"\" -C \"" + unpacked.wstring() + L"\"");
  Log(L"Unpacked the update (tar " + std::to_wstring(tar) + L").");
  if (tar != 0) return false;

  // The zip holds one "Zangetsu" folder (or the files directly).
  fs::path source = unpacked;
  if (fs::exists(unpacked / L"Zangetsu" / L"Zangetsu.exe", ec)) {
    source = unpacked / L"Zangetsu";
  }
  if (!fs::exists(source / L"Zangetsu.exe", ec)) {
    Log(L"The update has no Zangetsu.exe.");
    return false;
  }

  // Copy over the app folder, retrying files Windows is still releasing.
  // robocopy exit codes below 8 mean success.
  const int copy = RunHidden(L"\"" + SystemTool(L"robocopy.exe") + L"\" \"" +
                             source.wstring() + L"\" \"" + o.app +
                             L"\" /E /R:20 /W:1 /NP /NFL /NDL /NJH /NJS");
  Log(L"Copied the new files (robocopy " + std::to_wstring(copy) + L").");
  fs::remove_all(unpacked, ec);
  return copy >= 0 && copy < 8;
}

}  // namespace

int APIENTRY wWinMain(HINSTANCE, HINSTANCE, wchar_t*, int) {
  Options o;
  if (!ReadOptions(o)) return 2;
  g_log_path = o.work + L"\\update.log";
  Log(L"Updating Zangetsu with " + o.file);

  WaitForApp(o.pid);
  Log(L"Zangetsu closed.");

  if (EndsWithNoCase(o.file, L".exe")) {
    // The installer reopens Zangetsu itself; if it never ran, reopen the
    // old version so the user is not left without the app.
    if (!RunInstaller(o)) StartZangetsu(o.app);
    return 0;
  }

  const bool ok = ApplyZip(o);
  Log(ok ? L"Update applied." : L"Update failed; opening the old version.");
  // Either way Zangetsu comes back: new version, or the old one with the
  // update still offered in the sidebar.
  StartZangetsu(o.app);
  return ok ? 0 : 1;
}
