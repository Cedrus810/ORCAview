# ORCAview

轻量级原生桌面分子编辑器、蛋白 QM/MM 分区工具、ORCA 输入/结果查看器与出版级渲染出图软件。  
查看 [产品设计](DESIGN.md) · [开发待办与验收清单](TODO.md)

## 核心能力（纯 Rust 零外部计算软件依赖）

- **3D 分子视口与蛋白分层渲染**：`wgpu` 解析球面着色 + 4x MSAA + 双/三/芳香多重键 + 蛋白卡通 Ribbon + 透明底/出版白底切换。
- **分子建模与几何测量**：内坐标（键长/键角/二面角）拖动预览与单次撤销；元素/官能团/环系片段连接、一键自动补氢 (`+H`)、改键级与删原子；全分子键长/键角/二面角/原子键数统计表（支持复制 CSV）与 3D 画布实时固定标注。
- **蛋白口袋与 QM/MM 分区**：支持选区表达式、邻域半径实时预览、QM/MM 归属与 Active/Fixed 四态独立控制、跨区共价键逐条定位与边界移动、ORCAFF 拓扑顺序核对。
- **ORCA 原生 Job Setup 与结果查看**：支持 SP / Opt / Freq / OptTS / ZOOM-NEB-TS / Relaxed Scan / GOAT / `%compound` / QMMM，复合方法 (`-3c`) 自动联动基组，单核 `%maxcore` 总内存提醒，0-based 冻结/扫描坐标与独立任务目录导出；支持 `.inp` 导入、`.out` / `_trj.xyz` 能量曲线与 3D 简正振动动画。
- **轨道等值面与双引擎出图**：支持 `.cube` 轨道/电子密度解析与 Surface Nets 半透明双色等值面；支持 **快速 GPU (4x MSAA)** 与 **多核 BVH 出版级光线追踪（阴影 + AO + PyMOL 风格轮廓描边 + 4×4 SSAA + 透明底 PNG）**。
- **多格式文件与无损项目**：支持 `.xyz` / `.pdb` / `.cif` / `.mol2` / `.inp` / `.out` / `.cube` 及无损 `.orcaview.json` 项目保存与恢复。

## 目录结构

```text
ORCAview/
├── Cargo.toml                  # Rust Workspace 配置 (MIT)
├── DESIGN.md                   # 产品与交互设计稿
├── TODO.md                     # 分优先级开发待办与验收清单
├── crates/
│   ├── orcaview-core/          # 纯 Rust 分子核心：拓扑、建模、内坐标与几何报告、QM/MM、ORCA Job/IO、Cube 等值面、项目存档
│   ├── orcaview-render/        # wgpu 3D 视口（解析球面/多重键/卡通/等值面）、无损 PNG 编码与 BVH 出版级光线追踪器
│   ├── orcaview-worker/        # Rust ↔ Python 长度前缀 JSON+Binary Stdio 协议与任务版本校验
│   └── orcaview-app/           # eframe/egui 桌面壳：菜单栏、工具栏、右键菜单、建模/几何/QM-MM/Job/结果/轨道/导出/诊断面板
├── python/
│   └── orcaview_worker/        # 按需启动的 Python 工作进程（OPI / RDKit / xTB 适配层）
└── samples/
    ├── butane.xyz              # 正丁烷（旋转与二面角编辑验证）
    ├── butane_opt_freq.out     # ORCA Opt+Freq 输出样例（能量曲线 + 3D 振动动画）
    ├── h2o_homo.cube           # 水分子 HOMO 轨道 Cube 样例（双色半透明等值面）
    ├── mini_pocket.pdb         # 双链同号残基 + 配体 + Zn + 水（QM/MM 验证）
    └── helix_pocket.pdb        # 蛋白螺旋口袋样例（卡通与棒状混合显示）
```

## 构建与运行

1. 安装 Rust 工具链（含 `cargo`）：<https://rustup.rs>
2. 运行单元测试：
   ```bash
   cargo test
   ```
3. 启动桌面端并打开任意样例：
   ```bash
   cargo run -p orcaview-app -- samples/butane.xyz
   cargo run -p orcaview-app -- samples/butane_opt_freq.out
   cargo run -p orcaview-app -- samples/h2o_homo.cube
   cargo run -p orcaview-app -- samples/helix_pocket.pdb
   ```
