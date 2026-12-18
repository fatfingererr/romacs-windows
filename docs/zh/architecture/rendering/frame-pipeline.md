# 帧处理管线

不可变快照是编辑器执行与呈现之间的同步点。渲染工作绝不遍历活动 Lisp 对象。

<ArchifyDiagram name="frame-pipeline" />

**虚拟机的职责**止于生成结构良好的显示数据。**布局的职责**是将其纯转换为已定位内容。**显示运行时的职责**是线程与表面所有权。**渲染器的职责**是 GPU 绘制。

这条管线允许丢弃过期或被取代的帧，而不影响编辑器正确性。

---

<small>更多见：[Romacs 架构](https://github.com/romacs-org/romacs/blob/d82d94c377c90f641ef8d65ccf5aee1ad1c421ac/ARCHITECTURE.md) `d82d94c3`</small>
