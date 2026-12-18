---
layout: home

hero:
  name: Romacs for Windows
  text: 以图解认识原生 Lisp 机器模拟器
  tagline: 循序渐进地理解 Rust 与 Emacs Lisp 运行时、不可变 GPU 显示、进程所有权及原生 Windows 能力。
  actions:
    - theme: brand
      text: 从系统开始
      link: /zh/architecture/
    - theme: alt
      text: 探索 Windows 设计
      link: /zh/porting/
    - theme: alt
      text: 阅读源码基线
      link: /zh/reference/source-baseline

features:
  - title: 每页一个概念
    details: 通过简短而专注的页面，从系统分层逐步学习所有权、协议、原生机制与验证。
  - title: 先图解，再深入细节
    details: 使用流程图、时序图、状态图与决策表说明每项契约的运作方式。
  - title: Rust 与 Emacs Lisp
    details: 理解 Rust 为何负责原生虚拟机，而 Emacs Lisp 负责命令、模式、策略与可扩展性。
  - title: 不可变引用
    details: 源码引用采用完整 commit hash 与 GitHub permalink，将设计契约和持续变化的分支状态分开。
---

**两份相辅相成的指南。**

[架构](/zh/architecture/)说明 Romacs Lisp 机器模拟器的共同设计：求值、编辑器状态、快照、并发、渲染、服务与不变量。

[移植设计](/zh/porting/)说明这些契约底层的原生 Windows 机制：路径、SID、ACL、文件、内存、窗口、进程与代理。

**选择阅读路径。** 新读者可从[系统分层](/zh/architecture/system-layers)开始；关注 Windows 的读者可从[移植原则](/zh/porting/principles)开始；维护者可直接查阅[不可变能力矩阵](/zh/porting/capability-matrix)。
