# README previews / 首页预览

LiteTray renders its native taskbar preview and clock flyout on an isolated Windows desktop with sample weather and calendar entries. Each language has a light and a dark set.

首页使用隔离桌面上的原生控件渲染任务栏和时间弹层。天气和日程为示例数据。每种语言各有浅色和深色两套图。

| File / 文件 | Native output / 原生输出 |
| --- | --- |
| `taskbar-{en,zh}-{light,dark}.png` | `settings-{light,dark}-taskbar.png` |
| `flyout-side-{en,zh}-{light,dark}.png` | Standard / 普通 · `settings-{light,dark}-flyout.png` |
| `flyout-stacked-{en,zh}-{light,dark}.png` | Code / 代码 · `settings-{light,dark}-flyout.png` |

## Render on Windows / 在 Windows 上渲染

```powershell
$previousCode = $env:LITETRAY_RENDER_CODE
$previousSoft = $env:LITETRAY_RENDER_SOFT
try {
    foreach ($language in 'zh-cn', 'en') {
        $env:LITETRAY_RENDER_CODE = $null
        $env:LITETRAY_RENDER_SOFT = '1'
        .\tools\Render-UI.ps1 -OutputDirectory "local\readme-$language" -Language $language
        $env:LITETRAY_RENDER_SOFT = $null
        $env:LITETRAY_RENDER_CODE = '1'
        .\tools\Render-UI.ps1 -OutputDirectory "local\readme-code-$language" -Language $language
    }
} finally {
    $env:LITETRAY_RENDER_CODE = $previousCode
    $env:LITETRAY_RENDER_SOFT = $previousSoft
}
```
