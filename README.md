# ORCAview

轻量级原生桌面分子编辑器、蛋白 QM/MM 分区工具与 ORCA 结果查看器。
查看 [产品设计](DESIGN.md) · [开发待办与验收清单](TODO.md)

> **当前状态**：架构骨架（Skeleton）已搭建完成。因在无 Rust 编译器的临时环境生成，首次迁移到开发机后请先执行 `cargo check` 与单元测试，按实际工具链版本微调 `eframe`/`wgpu` 胶水层。

## 目录结构

```text
ORCAview/
├── Cargo.toml                  # Rust Workspace 配置
├── DESIGN.md                   # 产品与架构设计稿
├── crates/
│   ├── orcaview-core/          # 纯 Rust 分子核心：稳定原子 ID、拓扑、选择与内坐标、QM/MM 分区、Delta 撤销、XYZ/PDB 解析、相机与 CPU 射线拾取
│   ├── orcaview-render/        # wgpu 3D 视口抽象：离屏 MSAA 渲染目标、实例化球棍管线、WGSL 着色器
│   ├── orcaview-worker/        # Rust ↔ Python 长度前缀 JSON+Binary Stdio 协议与任务版本校验
│   └── orcaview-app/           # eframe/egui 桌面壳：菜单栏、单行工具栏、点击/拖动状态机、右键菜单、QM/MM 浮动面板
├── python/
│   └── orcaview_worker/        # 按需启动的 Python 工作进程（OPI / RDKit / xTB 适配层骨架）
└── samples/
    ├── butane.xyz              # 正丁烷测试样例（用于 M0/M1 旋转与二面角编辑）
    └── mini_pocket.pdb         # 双链同号残基 + 配体 + Zn + 水的迷你蛋白口袋样例（用于 QM/MM 验证）
```

## 迁移到开发机后的第一步

1. 安装 Rust 工具链（含 `cargo`）：<https://rustup.rs>
2. 先验证零 GUI 依赖的核心模块与单元测试：
   ```bash
   cargo test -p orcaview-core
   ```
3. 编译整个工作区并运行 M0 窗口：
   ```bash
   cargo run -p orcaview-app -- samples/butane.xyz
   ```
4. （可选）测试 Python Worker 协议连通性：
   ```bash
   python -m python.orcaview_worker
   ```
