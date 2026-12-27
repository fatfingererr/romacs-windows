# 下载常见问题

这些回答区分 Windows 下游发行版与上游 Romacs。

<details>
<summary>这是 Romacs 的官方发行版吗？</summary>

不是。这是一个友好的下游 fork，把 Romacs 原生带到 Windows，并跟随上游的发布。Romacs 本身在 [romacs-org/romacs](https://github.com/romacs-org/romacs) 开发。

</details>

<details>
<summary>我应该下载哪个文件？</summary>

zip：这个 Alpha 没有安装程序。先[验证它](/zh/download/sha256)，解压到单独的文件夹，在那里启动 `romacs.cmd`。程序包里的 `README.txt` 有更多说明。

</details>

<details>
<summary>Romacs 启动前 Windows 发出警告，为什么？</summary>

程序没有 Authenticode 签名，因此 Windows 可能显示 SmartScreen（"Windows 已保护你的电脑"）或"打开文件 - 安全警告"。请先验证下载。解压前先解除 zip 的锁定（属性中的**解除锁定**）可以避免文件警告。

</details>

<details>
<summary>Linux 版本在哪里？</summary>

在上游的 [Releases](https://github.com/romacs-org/romacs/releases)，安装方法见上游的[安装说明](https://github.com/romacs-org/romacs#install)。

</details>

<details>
<summary>问题应该报告到哪里？</summary>

这个 Windows 构建的问题：[本 fork 的 issues](https://github.com/fatfingererr/romacs-windows/issues)。请写明你的 Windows 版本（`winver`）、显卡、你做了什么，以及 `BUILD-INFO.txt` 的前几行。不要附上设置、会话日志或历史记录：其中可能含有私人文字。在 Linux 上也会发生的问题：[上游的 issues](https://github.com/romacs-org/romacs/issues)。

</details>

<details>
<summary>如何从开发者预览版升级？</summary>

停止 agent 会话，关闭 Romacs，把新的 zip 解压到一个**新**文件夹，从那里启动，然后删除旧文件夹。设置、历史记录和会话都在你的用户文件夹中，会保留下来。

</details>
