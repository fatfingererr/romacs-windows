# Download FAQ

These answers separate the Windows downstream distribution from upstream Romacs.

<details>
<summary>Is this an official Romacs release?</summary>

No. It is a friendly downstream fork that brings Romacs to Windows natively and follows upstream's releases. Romacs itself is developed at [romacs-org/romacs](https://github.com/romacs-org/romacs).

</details>

<details>
<summary>Which file do I download?</summary>

The zip: this Alpha has no installer. [Verify it](/download/sha256), extract it to a folder of its own and start `romacs.cmd` there. The package's `README.txt` says more.

</details>

<details>
<summary>Windows warns before Romacs starts. Why?</summary>

The programs carry no Authenticode signature, so Windows may show SmartScreen ("Windows protected your PC") or an "Open File - Security Warning". Verify the download first. Unblocking the zip before you extract it (its Properties, **Unblock**) avoids the file warning.

</details>

<details>
<summary>Where is the Linux build?</summary>

Upstream, in its [Releases](https://github.com/romacs-org/romacs/releases), with its [installation instructions](https://github.com/romacs-org/romacs#install).

</details>

<details>
<summary>Where do I report a problem?</summary>

For this Windows build: [the fork's issues](https://github.com/fatfingererr/romacs-windows/issues). Give your Windows version (`winver`), your graphics adapter, what you did, and the first lines of `BUILD-INFO.txt`. Do not attach settings, session journals or histories: they may hold private text. For anything that also happens on Linux: [upstream's issues](https://github.com/romacs-org/romacs/issues).

</details>

<details>
<summary>How do I upgrade from a developer preview?</summary>

Stop agent sessions, close Romacs, extract the new zip to a **new** folder, start it from there, then delete the old folder. Settings, history and sessions are in your user folder and stay.

</details>
