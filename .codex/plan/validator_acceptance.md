# validator 工具验收记录

验收日期：2026-10-13。范围：neocrates 新增公共校验工具；本地、离线验证真实工作簿。没有上传身份证或改动原文件。

## 实现与契约

公开入口：`neocrates::helper::core::validator::Validator`。

| 方法 | 实现 | 输入契约 |
| --- | --- | --- |
| `is_cn_identity_number(&str) -> bool` | `idcard 0.3.0` | trim 后严格18位ASCII；前17位数字，末位数字或X/x；检查日历日期及GB 11643校验位 |
| `is_cn_mobile(&str) -> bool` | `phonenumber 0.3.10+9.0.33` | trim 后11位ASCII数字；结果国家必须CN，号码有效且类型为手机或固话/手机共用类型 |
| `is_email(&str) -> bool` | 既有 `validator 0.20.0` | trim 后检查邮箱语法，无联网请求 |

空值三个方法均返回false；可选字段由业务调用方跳过空值。不会改写存储值、自动计算替换身份证末位或升级15位身份证。

身份证是格式、日历日期、校验位检查，不核验签发行政区、未来出生日期、证件签发真实性或人证一致性。手机号不证明已开通，邮箱不证明可投递。validator.js的省码和未来日期规则更严格，因此本次样本结果一致不代表两个库全部语义相同。

保留旧 `Utils` 方法、crate根 `validator` 再导出及既有依赖版本。Lanningcloud成员导入未接入此新模块，生产任务没有重跑。

## 工具检查

| 检查 | 结果 |
| --- | --- |
| `cargo test --locked --lib helper::core::validator::tests` | PASS：9个测试，0失败；其他30个测试未运行 |
| `cargo build --locked --example validate_identity_numbers` | PASS：通过公开模块路径调用工具 |
| `rustfmt --edition 2024 --check src/helper/core/validator.rs examples/validate_identity_numbers.rs` | PASS |
| `git diff --check` | PASS |
| 非法JSON输入的CLI处理 | PASS：退出码1、stdout空、stderr通用错误，不回显输入 |

单元测试使用公开标准样例及合成边界值，覆盖X/x、数字校验位、合法闰日、非法日期、错误校验位、15/17/19位、空白、非ASCII、不可见字符、有效/无效手机号及邮箱。

审查发现并修复手机号国家边界：`parse(Some(CN), ...)`仍会识别00国际拨号。公开测试样例 `00298211234` 在修复前使拒绝测试失败；增加解析结果国家CN条件后，该测试和其余8个测试全部通过。

idcard依赖对18字节非ASCII输入可能发生UTF-8切片panic；外层先检查长度和ASCII字符，Unicode拒绝测试通过。

## 两份真实工作簿逐行验收

读取工作表“心理成员”，按表头识别身份证列，全部业务行参与验证。原始字符串仅在本地内存，经stdin传入实际编译的Rust工具；工具输出仅bool数组。

独立基线：validator.js 13.15.35，以及逐位Horner MOD 11-2算法、独立日期检查。基线执行首尾trim；Rust接收未经trim的原字符串，以验证自身处理。

| 文件 | 业务行 | 非空身份证 | Rust通过 | 非空拒绝 | 空值拒绝 | 与两套基线差异 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 小学学生信息.xlsx | 928 | 928 | 915 | 13 | 0 | 0 |
| 初中学生信息.xlsx | 1073 | 1067 | 1060 | 7 | 6 | 0 |
| 合计 | 2001 | 1995 | 1975 | 20 | 6 | 0 |

“非空拒绝”是原始数据未通过规则，不是工具测试失败。换用库后，这20条原值仍不能通过校验；不能凭校验公式直接改最后一位，应核对证件原文及录入/导出链路。

脱敏明细（行号均为所提供工作簿的Excel行号）：

- 小学：273行19位；63、152、213、224、264、382、712、718、773、792、800、927行校验位不匹配。其中224行同时为未来出生日期。
- 初中：48行19位；191、194、240、373、411、486行校验位不匹配。其中486行同时为未来出生日期。
- 初中895行存在首尾空白，未经预处理传给Rust工具后通过。
- 所有非空身份证单元格均为文本，无公式。上述两条未来日期本次也因校验位错误而被Rust拒绝，不能据此宣称工具限制未来日期。

## 数据完整性与复核

两份原文件前后SHA256一致；脱敏报告及源码未包含所提供的真实身份证原值。

| 对象 | SHA256 |
| --- | --- |
| 小学学生信息.xlsx | `7b85a3dcd2774b5e931e65f87cdc6871dd6356cce0a6b0c1c37e5d6b6340a20a` |
| 初中学生信息.xlsx | `caaa70b86946ebd2885e4c7e780b6c9e36803322d6f90b50f11e1c24360fa1a6` |
| 最终验收二进制 | `2dde35786f7fd4e75c91e3640d02a73012cf2777fc829558dbaecc1a27ab5872` |

本地验收脚本：`/tmp/neocrates-validator-acceptance/compare_rust.py`，调用同目录`workbook_baseline.py`。机器报告：`/tmp/neocrates-validator-acceptance/rust-comparison-redacted.json`。这些临时脚本包含输入文件路径，不包含真实号码。

执行：在neocrates目录先运行上述build命令，再运行 `python3 /tmp/neocrates-validator-acceptance/compare_rust.py`。示例程序输入JSON字符串数组，输出同长度bool数组。

未执行：全features矩阵、完整仓库测试、crate发布、应用接入及生产重导。此次验证结论仅为新增工具的默认features编译、聚焦测试、上述两文件全量数据对照。没有提交或暂存Git修改。
