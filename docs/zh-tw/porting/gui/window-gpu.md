# 視窗與 GPU 主機

`winit` 提供原生視窗與事件流，Vulkan 上的 `wgpu` 透過顯示執行階段呈現不可變場景。

<ArchifyDiagram name="porting-gui-window-gpu" />

**執行緒邊界。** 算繪執行緒不存取使用中的 Lisp 物件，也不修改緩衝區。視窗系統與 GPU 錯誤由主機和顯示執行階段處理。

**表面復原。** 表面或裝置復原後，根據有效快照重建呈現；編輯器狀態仍是權威來源。

---

<small>更多見：[Windows 設計基線](https://github.com/fatfingererr/romacs-windows/blob/7335923d8dc3a059f3932af448654afa9accf460/README.md) `7335923d`</small>
