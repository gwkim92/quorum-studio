# Rust 개발 사본의 통합 전 검증 기록

아래 입력과 결과는 개발 사본의 최초 검토 시점에 한정된다. 통합 전 코드는 `e33f83a`에 보존했다. 이후 `c2acc18`까지의 수정과 추가 회귀 검사를 통합했으므로 현재 체크아웃에는 아래 해시를 적용하지 않는다. 현재 버전은 저장소 루트에서 다음과 같이 검증한다.

```sh
unset QUORUM_DATA_DIR HABLYU_DATA_DIR
npm ci --ignore-scripts
npm test -- --test-concurrency=3
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
npm run test:rust
# Chrome을 설치한 macOS에서 임시 프로필로 실행
npm run test:rust:ui
QUORUM_TEST_PRIVATE_CHROME=1 node --test --test-name-pattern='private Chrome opens' scripts/rust-classic-browser-checks.mjs
```

2026-12-14 KST · macOS · 기준 커밋 `ab5793c`에 아래 미커밋 소스가 적용된 상태. Node v22.22.3, Cargo 1.95.0. 이 기록은 독립 검토 전에 로컬에서 실행한 결과다.

| 검사 | 결과 |
| --- | --- |
| Rust 호스트 | 단위 322건과 독립 실행 파일 1건 통과 |
| 다른 Rust 패키지 | 104건 통과 |
| 기존 JavaScript | 835건 통과. 289개 모듈과 잠금 파일 확인 |
| 설치형 호스트와 모의 CLI 등 | 관련 검사 145건 중 첫 실행에서 7건 실패. 개별 재검사 및 해당 파일 재실행으로 아래 원인을 확인 |
| 변경 후 집중 검사 | 작업·프로토콜 17건, 한도 회복 9건 통과. 앞 행과 중복되는 항목 포함 |
| 정적 검사 | Cargo fmt 전체, 호스트 Clippy 전체 대상 경고 금지, git diff 공백 검사 통과 |

## 최종 검토 환경에서 확인할 수 있는 자료

19시 26분의 읽기 전용 검토에서 Cargo의 잠금 파일과 JavaScript의 임시 인증 폴더를 만들 수 없었다. 기존 `target/debug`에는 수정 전 테스트 316개가 들어 있었다. 해당 빌드와 검토 권한은 그대로 두었다.

19시 27분부터 같은 소스와 잠금 파일로 별도의 로컬 검사를 실행했다. `target/review-20261214-1927/`에 각 명령의 원본 출력, 시작·종료 시각, 종료 코드, 입력 517개와 결과 파일의 SHA-256을 남겼다. Rust 워크스페이스 427건, JavaScript 835건, 호스트 프로토콜·한도 복구·작업 흐름 26건, 호스트 Clippy와 정적 검사 결과를 포함한다. 앞 표와 겹치므로 합산하지 않는다. 로그 대조는 검토 프로세스가 직접 전체 검사를 실행한 것과 구분한다.

로컬 기록과 현재 파일의 일치 여부를 확인하는 명령은 다음과 같다.

```sh
D=target/review-20261214-1927
shasum -a 256 -c --quiet "$D/inputs.sha256"
(cd "$D" && shasum -a 256 -c results.sha256)
cat "$D/commands.tsv"
grep '^test result:' "$D/rust.log"
tail -n 9 "$D/js.log" "$D/controls.log"
tail -n 3 "$D/clippy.log"
```

재검토 중에는 같은 Cargo 실행에서 생성된 322개 테스트의 호스트 실행 파일도 이 폴더에 있다. 추가된 6건은 Cargo 잠금 파일이나 임시 인증 폴더를 생성하지 않고 직접 실행할 수 있다. 검토 종료 후 임시 실행 파일은 정리한다. `target` 아래의 자료는 로컬 검증 전용이며 저장소 배포 대상에서 제외된다.

```sh
D=target/review-20261214-1927
(cd "$D" && shasum -a 256 -c binary.sha256)
"$D/quorum-native-tests" --list | tail -n 1
"$D/quorum-native-tests" --test-threads=1 claude_expiry_after_init quota_checkpoint_is_bound task_context_counts_only terminal_notices_without_partial scoped_gh_
```

## 실패와 재검사

- 동시에 수행한 초기 검사에서 JavaScript 3건과 임시 호스트 기동 3건이 시간 안에 끝나지 않았다. 개별 실행은 6건 모두 통과했다. JavaScript 전체 검사도 동시 실행 수를 3으로 줄여 통과했다.
- 설치형 화면 검사 2건은 의존성 준비 전에 빌드한 실행 파일에서 Markdown 모듈이 비어 있었다. 패키지 잠금 파일에 고정한 모듈을 갖추고 새로 빌드한 뒤 기존 검사 2건이 통과했다.
- Claude 초기화만으로 재시도를 막던 기존 기대값을 변경했다. 초기화 직후의 세션 만료는 재시작하고 실제 응답 시작 후 만료는 오류로 끝나는지, 각 호출 순서까지 확인했다.
- 오류 이력 필터로 사용 한도 회복 직전의 미완성 답변도 사라졌다. 원본 공개 답변과 자동 재개 알림이 일치하는 경우에만 본문을 별도로 전달하도록 수정했다. 기존 본문 확인에 오류 안내 제외 검사를 추가했다.

## 재현 명령

의존성이 있는 작업 사본에서 실행한다. 아래 명령은 관련 검사를 묶어 다시 실행하는 방법이다.

```sh
unset QUORUM_DATA_DIR HABLYU_DATA_DIR
cargo test --locked -p quorum-native
cargo test --workspace --locked --exclude quorum-native
cargo fmt --all -- --check
cargo clippy --locked -p quorum-native --all-targets --no-deps -- -D warnings
git diff --check
npm test -- --test-concurrency=3
node --test --test-concurrency=1 scripts/rust-classic-{workflow,protocol,recovery}-checks.mjs
node --test --test-concurrency=1 scripts/rust-classic-{accounts,devtools,integrations,host,events,markdown,projects,storage,studio-ui}-checks.mjs scripts/rust-{terminal,isolation,review-cli,coordinator,provider,telemetry}-checks.mjs scripts/rust-workflow-*.mjs
```

## 테스트 출력 발췌

```text
test agent::transport_tests::claude_expiry_after_init_never_replays_started_work_or_quota_errors ... ok
test studio::classic::workflow::parity_tests::quota_checkpoint_is_bound_to_the_original_step_and_first_automatic_retry ... ok
test studio::classic::workflow::parity_tests::task_context_counts_only_completed_messages_without_rewriting_history ... ok
test studio::classic::workflow::parity_tests::terminal_notices_without_partial_output_distinguish_stops_from_failures ... ok
test terminal::tests::scoped_gh_keeps_ordinary_arguments_in_the_isolated_shell ... ok
test terminal::tests::scoped_gh_only_routes_direct_foreground_reads ... ok
ok - Claude recovers expiry before or after init once, without replay after output
ok - an interrupted quota-limited turn receives a fresh continuation once
ok - fresh local relay after session recovery · anti
ok - fresh local relay after session recovery · claude
ok - installed client serves the original layout and the complete local module graph
ok - the verified Markdown asset is frozen until restart and shares the host cache key
ok - without a room account the mock HTTPS push helper and PR use the same gh config
ok - a chosen GitHub account covers the mock push and default ready PR without changing the active login
ok - tool relay waits for room approval, supports one-shot, recall, rejection, cancellation and traces
```

로컬 임시 호스트와 모의 공급자를 사용했다. 실제 계정으로 편집·과금·원격 푸시·PR 생성·배포를 검증한 결과는 포함하지 않는다. 전체 `npm run test:rust`의 일부 통합 검사만 실행했다.

## 검사한 소스와 테스트의 SHA-256

```text
873864158d851f9421375824ed01e2a56e92c08a416439cbd6c358586907c224  crates/quorum-native/src/accounts.rs
8fbea809a1662a08a702c71a3777456e0000787d8094337f23e7f6d0b33f5ba8  crates/quorum-native/src/agent.rs
9ffc7b1460f407a53c3c80e109d3cd5ffcfbdb15e39a710ce4cd9871e5203e2d  crates/quorum-native/src/agent/anti_edit.rs
27e34296b4cd40e3f34d4b47dbef72a56162ca436404ae60a560d6442dc1e096  crates/quorum-native/src/isolation.rs
98202b6d4d75bfaaf81d9a049efd1111cc7575a6cbe14d2b002a1cdf6ffb76ec  crates/quorum-native/src/isolation/registered.rs
15f939c69f84986df5175f7a15e50ed3671dc77bba51b001b6b02ab523441fa4  crates/quorum-native/src/studio.rs
718dfb37c9595f2296af01610080ae684b95b2aa3107cc48bb73a3cc71132c8b  crates/quorum-native/src/studio/classic/devtools.rs
18d66b9b2a19968677aaf1075a20495e5651d496ab0693d0c47f6851afeff427  crates/quorum-native/src/studio/classic/devtools/agent_checks.rs
0fe5e8daf389d5702f9454f7129fc26313032029a0c0cfc196c34cabf17a6538  crates/quorum-native/src/studio/classic/devtools/ci.rs
9d9a7e2122521705f166f1331967eb66bf968b99182b2fbe7e30c34b116efb7f  crates/quorum-native/src/studio/classic/devtools/publish.rs
9f76e8b12653215f6259e6cd73b7b0054d8f6081f7a7fd41e0cc3dd4ee3603b3  crates/quorum-native/src/studio/classic/integrations/mcp/bridge.rs
8a9d65a0455e5a9af7132358c2ae4d6c653a86fd481acdd8d04b7926151928f6  crates/quorum-native/src/studio/classic/integrations/mcp/gate.rs
c7105f5ed9d04785b7a14b568369f592bf35de539bf2e80eb86d82fb1f9cafd9  crates/quorum-native/src/studio/classic/rooms.rs
f6be80b946103cf24a78541250e392614db83ac4ad2069e48db4b20e30037c5f  crates/quorum-native/src/studio/classic/rooms/briefs.rs
dc8615df2dc52e1ee0900711110d7df9e31af7c3a459092d6b8ab337da9db0dc  crates/quorum-native/src/studio/classic/workflow.rs
a8adf62fdd6f6414910390d75a958d3d7f2093b69e202ac513295719aa183794  crates/quorum-native/src/studio/classic/workflow/checks/review.rs
e549a364eaa3f81516cb6107a898377e0072683cbba5f7d69686009c41616e82  crates/quorum-native/src/studio/classic/workflow/parity_tests.rs
979b6b80d8db5ef733d543f94c925b67a7938b01c52db422493eb07d7301bba3  crates/quorum-native/src/studio/classic/workflow/reply.rs
871a77a5fd10ec942ade31c73e55bfb4934922170b5086a8e155f17555692c22  crates/quorum-native/src/studio/dispatch.rs
0c7fa297328112a7eb27ae988d3078fa5e7096eec27cf98c84745bb0ec7c3f9f  crates/quorum-native/src/studio/dispatch/reconnect.rs
c6b8d704d91f1cfc870732e8b8a5653b10cdb400804cc5bd921f97e192bd9f4f  crates/quorum-native/src/studio/local.rs
faa7a30792aed3a3d1c59d749abd8a335167afcf79f606cb5bed83af55842301  crates/quorum-native/src/studio/local/protocol.rs
b65f5059a71dc659389aa46ac8c221154962903e9a82546600307a02c95060c7  crates/quorum-native/src/studio/local/tests.rs
29877116b2de5e7ef0f199615b43d0904f619c8d4e8e630ee3cb72bb73c347ab  crates/quorum-native/src/terminal.rs
ed449c691c74796713875fc80cf15444d9399baf69bfb999535cee75039cdf33  crates/quorum-native/src/terminal/agent.rs
d0a64492047246286434ad046f07a1684dc4c5c1e62ec09be1a149fdb1eec676  public/app.js
c7e1515e0308a82d185060c2f028d773b0d0b886cc711b6c29ed511ab878f938  public/feed-groups.js
a9c49983d3437081c6c342bded786ee6f4e4c70b5e0c2330945b8fd23b270d09  scripts/rust-classic-devtools-checks.mjs
c85fd8d4d2a48c8fde94fd04f1bd76f1988845e8919cc44fcb81d3ea01059e42  scripts/rust-classic-integrations-checks.mjs
38ca4b0a2c8478098412c54dc34fe1f944df7e72ed571881d203170217051ee2  scripts/rust-classic-protocol-checks.mjs
cf998f8b07f962470e6fc1c897a8fc9951e2db00af368b578276f75ef2d30091  scripts/rust-classic-recovery-checks.mjs
3b23c5efdea6c9c20c88426d7ad9950e64a10b00de8264f0915a2d30736e7c37  scripts/rust-classic-workflow-checks.mjs
050b759fe365b0c100eb33d9fe1bf8a0ae8dcf6948dda824f95e5b7a16e0248b  test/feed-groups.test.js
```
