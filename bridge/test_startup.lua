-- Run from the repository root with fuscript.exe -l lua -x "dofile([[bridge/test_startup.lua]])".
-- Real Win32 path expansion, mocked host identity and launch. No subprocess.
local api = require("ffi")
local launchCount = 0
local exe = [[C:\Program Files\Blackmagic Design\DaVinci Resolve\Resolve.exe]]
local fake = setmetatable({
    C = setmetatable({
        GetModuleFileNameW = function(_, path)
            for i = 1, #exe do path[i-1] = exe:byte(i) end
            return #exe
        end,
        GetFileAttributesW = function(_) return 0 end
    }, {__index = function(_, k) return api.C[k] end}),
    load = function(lib)
        assert(lib == "shell32")
        return {
            ShellExecuteW = function(_, _, path)
                local len = 0
                while path[len] ~= 0 do len = len + 1 end
                local suffix = [[\ResolveWheel\ResolveWheel.exe]]
                assert(len > #suffix and path[1] == 58)
                for i = 1, #suffix do
                    assert(path[len - #suffix + i - 1] == suffix:byte(i))
                end
                launchCount = launchCount + 1
                return 33
            end
        }
    end
}, {__index = api})
local function startup()
    local chunk = assert(loadfile("bridge/ResolveWheel.scriptlib"))
    setfenv(chunk, setmetatable({
        require = function(lib) assert(lib == "ffi"); return fake end,
        os = {}
    }, {__index = _G}))
    chunk()
end
startup()
startup()
assert(launchCount == 1)
_G.ResolveWheelLaunched = nil
exe = [[C:\Program Files\Blackmagic Design\DaVinci Resolve\fuscript.exe]]
startup()
assert(launchCount == 1)
local disabled = assert(loadfile("bridge/ResolveWheel.scriptlib"))
local hint = ""
setfenv(disabled, {
    _G = {},
    pcall = pcall,
    tostring = tostring,
    print = function(msg) hint = msg end
})
disabled()
assert(hint:find("ResolveWheel Start", 1, true))
print("ResolveWheel startup tests passed")
