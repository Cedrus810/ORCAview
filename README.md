# ORCAview

轻量级原生桌面分子编辑器、蛋白 QM/MM 分区工具、ORCA 输入/结果查看器与出版级渲染出图软件。  
查看 [产品设计](DESIGN.md) · [开发待办与验收清单](TODO.md)

## 核心能力（纯 Rust 零外部计算软件依赖）

- **3D 分子视口与蛋白分层渲染**：`wgpu` 解析球面着色 + 4x MSAA + 双/三/芳香多重键 + 蛋白卡通 Ribbon + 透明底/出版白底切换；按元素 / 链 / 残基 / 二级结构着色，水、氢、离子分别显隐，隐藏所选与仅显示所选不改变计算集合。
- **分子建模与几何测量**：内坐标（键长/键角/二面角）拖动预览与单次撤销；全部 118 种元素/官能团/环系片段连接、一键自动补氢 (`+H`)、改键级与删原子；全分子键长/键角/二面角/原子键数统计表（支持复制 CSV）与 3D 画布实时固定标注。
- **蛋白口袋与 QM/MM 分区**：支持选区表达式、邻域半径实时预览、QM/MM 归属与 Active/Fixed 四态独立控制、跨区共价键逐条定位与边界移动、连接氢位置预览、命名选择集、ORCAFF 拓扑顺序核对。
- **ORCA 原生 Job Setup 与结果查看**：支持 SP / Opt / Freq / OptTS / ZOOM-NEB-TS / Relaxed Scan / GOAT / `%compound` / QMMM，复合方法 (`-3c`) 自动联动基组，单核 `%maxcore` 总内存提醒，0-based 冻结/扫描坐标与独立任务目录导出；支持 `.inp` 导入、`.out` / `_trj.xyz` 能量曲线与 3D 简正振动动画。
- **轨道等值面与双引擎出图**：支持 `.cube` 轨道/电子密度解析与 Surface Nets 半透明双色等值面；支持 **快速 GPU (4x MSAA)** 与 **多核 BVH 出版级光线追踪（阴影 + AO + PyMOL 风格轮廓描边 + 4×4 SSAA + 透明底 PNG）**。
- **多格式文件与无损项目**：支持 `.xyz` / `.pdb` / `.cif` / `.mol2` / `.inp` / `.out` / `.cube` 及无损 `.orcaview.json` 项目保存与恢复（含着色方式与隐藏原子）；Windows 与 WSL 下打开 / 另存为调用系统原生文件对话框（`Ctrl+O` / `Ctrl+S` / `Ctrl+Shift+S`）。

## 可选：Python 计算工具

以下功能通过独立的 Python 进程完成，首次使用时才启动；没有 Python 时其余功能不受影响。

- **Clean Geometry**（Tools 菜单）：RDKit MMFF94 / UFF 或 GFN2-xTB 预优化，候选结构以橙色线叠合显示，采用后可一步撤销。
- **分子轨道**（Results → 分子轨道）：能级图、HOMO / LUMO、α / β 切换；点一个能级即调用 `orca_plot` 生成等值面。需要 `.gbw` 与 `.out` 在同一目录。
- **更多原子电荷**（结果窗口的电荷页）：从 `.property.txt` 读取 Hirshfeld / CHELPG / MBIS。
- **OPI 输入**（QM/MM 任务生成器）：由 ORCA Python Interface 生成 `%qmmm` 输入，预览、复制与导出为同一份文本。
- **环境检测**（Help → Diagnostics）：填写 Python、ORCA、xTB 路径后点“保存并检测”，设置保存在 `~/.config/orcaview/settings.json`。xTB 留空时会使用 ORCA 自带的 `otool_xtb`。

所需的包：`rdkit`（Clean Geometry）、`orca-pi`（OPI 输入、更多原子电荷）。画轨道只需要 ORCA。

## 目录结构

```text
ORCAview/
├── Cargo.toml                  # Rust Workspace 配置 (MIT)
├── Makefile                    # 构建/运行/安装入口；仓库在 WSL 的 /mnt 下时自动把产物放到 Linux 原生磁盘
├── DESIGN.md                   # 产品与交互设计稿
├── TODO.md                     # 分优先级开发待办与验收清单
├── crates/
│   ├── orcaview-core/          # 纯 Rust 分子核心：元素表、拓扑、建模、叠合、内坐标与几何报告、QM/MM、ORCA Job/IO、Cube 等值面、项目存档
│   ├── orcaview-render/        # wgpu 3D 视口（解析球面/多重键/卡通/等值面）、无损 PNG 编码与 BVH 出版级光线追踪器
│   ├── orcaview-worker/        # Python 工作进程的启动 / 取消 / 重启，长度前缀 JSON+Binary Stdio 协议
│   └── orcaview-app/           # eframe/egui 桌面壳：菜单栏、工具栏、右键菜单、建模/几何/QM-MM/Job/结果/轨道/导出/诊断面板
├── python/
│   └── orcaview_worker/        # 按需启动的 Python 工作进程（OPI / RDKit / xTB 适配层）
├── scripts/
│   ├── wsl-deps.sh             # WSL (Arch) 系统依赖一键安装
│   └── orcaview.cmd            # 从 Windows 侧启动 WSL 内构建的 ORCAview（经 WSLg 显示）
└── samples/
    ├── butane.xyz              # 正丁烷（旋转与二面角编辑验证）
    ├── butane_opt_freq.out     # ORCA Opt+Freq 输出样例（能量曲线 + 3D 振动动画）
    ├── h2o_homo.cube           # 水分子 HOMO 轨道 Cube 样例（双色半透明等值面）
    ├── mini_pocket.pdb         # 双链同号残基 + 配体 + Zn + 水（QM/MM 验证）
    └── helix_pocket.pdb        # 蛋白螺旋口袋样例（卡通与棒状混合显示）
```

## 构建与运行

桌面端基于 `eframe` + `wgpu`，在 Windows / macOS 上开箱即用；Linux 需要显卡的 Vulkan 驱动，包列表见下文 WSL2 小节和 [CI](.github/workflows/ci.yml)。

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

仓库自带 `Makefile` 封装了上述步骤（`make` 查看全部目标）：

```bash
make test                                 # cargo test + Python worker 测试
make run FILE=samples/helix_pocket.pdb    # 调试构建并启动
make install                              # 优化构建并安装到 ~/.local/bin/orcaview-app
```

### WSL2 / Arch Linux

仓库放在 Windows 盘（如 `/mnt/c/Users/you/ORCAview`）时**不要直接 `cargo build`**：`/mnt` 下的产物读写要经过 9p 协议，明显慢于 Linux 原生文件系统，而 `/tmp` 又是内存盘。`Makefile` 检测到仓库位于 `/mnt/` 下时，会自动把产物放到 `~/.cache/orcaview-target`（可用 `CARGO_TARGET_DIR` 覆盖）。

```bash
# 1. 系统依赖（需要 sudo）：编译工具链、Wayland/X11 运行库、Vulkan 驱动
bash scripts/wsl-deps.sh          # 等价于 sudo pacman -S --needed base-devel rust … vulkan-dzn

# 2. 优化构建并安装
make install

# 3. 在 WSL 任意目录启动
~/.local/bin/orcaview-app /mnt/c/Users/you/mols/ligand.xyz
```

- **硬件加速**：WSL 没有 `/dev/dri`。没装 Vulkan 驱动时 wgpu 会悄悄回退到 llvmpipe **纯 CPU 软渲染**——小分子看不出区别，蛋白、等值面和出图会明显卡顿。装了 `vulkan-dzn`（Vulkan → D3D12）后自动使用显卡。用 `RUST_LOG=info` 启动，日志应出现 `ORCAview GPU: … (backend: Vulkan)`；Diagnostics 面板也能看到当前设备。
- **路径**：Windows 风格的 `C:\dir\file.xyz`、`..\file.xyz` 会自动转换为 `/mnt/c/dir/file.xyz`，命令行参数和 File → Open 的路径输入框都支持。
- **中文字体**：界面字体依次回退到 `/mnt/c/Windows/Fonts/msyh.ttc`、`simhei.ttf` 和 Noto CJK；非 WSL 的 Linux 需安装 `noto-fonts-cjk`。
- **从 Windows 启动**：`make install` 之后运行 `scripts\orcaview.cmd [文件路径]`，窗口经 WSLg 直接出现在 Windows 桌面上。
