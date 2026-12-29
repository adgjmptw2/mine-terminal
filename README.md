# mine

![mine](docs/screenshot.png)

Windows용 작은 개인 터미널. 작업 공간(폴더)마다 탭·화면 분할, PowerShell(ConPTY), Claude Code·Codex·agy를 탭에서
바로 실행하고 상태(작업 중·확인 대기·끝남)를 보여 줌, 계정별 폴더와 사용량·한도 초기화권 표시.

Rust(`x86_64-pc-windows-gnu`) + [wry](https://github.com/tauri-apps/wry)·[tao](https://github.com/tauri-apps/tao)
(WebView2) + [xterm.js](https://github.com/xtermjs/xterm.js) 6. 번들러 없이 ES 모듈(`ui/`)을 그대로 exe에 넣습니다.

## 화면

- **홈**(탭 줄 맨 앞 고정 탭): 큰 시계·날짜, 세션 요약 한 줄, 카드 3개(열린 세션 전체·이 작업 공간의 새 세션·
  작업 공간). 켜면 항상 홈이 먼저이고, 저장된 탭은 탭 줄에서 기다림. 마지막 탭을 닫아도 창은 닫히지 않고 홈.
  홈이 보일 때만 1분에 한 번 시계를 그림.
- **탭 줄**(제목줄 자리): 홈, 알약 모양 탭, 오른쪽 끝에 사용량 고리(Claude·Codex 계정마다 하나, 계정이 둘 이상이면
  그림에 1·2 번호, agy, OpenCode)와 -ㅁX. 고리 옆 위는 5시간 %, 아래는 주간 %, 고리는 둘 중 더 찬 쪽. 창 끌기·화면
  가장자리 붙이기·두 번 클릭 최대화는 Windows 기본 동작. 탭이 많으면 휠로 넘김.
- **왼쪽**: 기본은 40px 띠(작업 공간 아이콘과 상태 점, 추가, 펼치기, 설정). **Ctrl+Shift+B**로 펼친 사이드바
  (268px: 시작 단추, 작업 공간마다 폴더·브랜치와 탭 목록)와 오가며 마지막 상태를 기억. Ctrl+B는 Claude Code
  (백그라운드 실행)·tmux가 써서 피함.
- **오케스트레이션 표시**(펼친 사이드바 아래쪽, 기본은 꺼짐. 설정 → 오케스트레이션, 탭 줄의 가로 막대 단추, 팔레트
  "오케스트레이션 표시"로 켜고 끔. 단축키는 비어 있음): 어떤 AI가 언제 일했는지 막대로. 막대 높이는 추론 수준(low·high·
  xhigh). 모양은 설정에서 둘 중 하나: **오늘 + 최근 15분**(기본. AI마다 한 줄, 세로선 오른쪽 15분은 더 넓게)과 **한 줄로
  모으기**(맨 아래 띠가 Claude, 그 위에 부른 AI들, 맨 위 점이 추론 수준을 정한 때. 누르면 최근 90분과 오늘을 오감).
  하루는 새벽 5시에 바뀌고 왼쪽 끝은 그날 처음 일한 때. Jev 줄은 추론 수준을 정한 때와 마지막 결정(Jev가 아니라 headroom의
  규칙이 정했으면 "규칙"). 고른 칸의 Claude Code 세션 것을 보이고, 홈이나 셸 칸에서는 모든 세션을 합침. Claude Code의 세션
  기록(`~\.claude\projects`)에서 시각·모델 이름·추론 수준만 읽고 부탁한 글과 답은 갖고 있지 않으며 어디에도 보내지 않음.
  안 보이거나 mine이 뒤에 있으면 읽기를 쉼. 창이 640px보다 낮으면 숨음. 끝을 알 수 없는 일은 20분 뒤 지움. 따로 만든 실행
  파일로 감싸 부른 AI는 못 알아봄. 줄은 아래 설정에서 일을 맡은 AI와 그동안 일한 AI만(Claude는 늘). 아직 일하지 않은 줄은
  설정의 모델·역할·추론을 보이고, 설정을 바꾸면 바로 따라 바뀜(일하는 중이면 실제로 부른 것).
- **오케스트레이션 설정**(설정 → 오케스트레이션): 기획·검수·두 번째 검수·사용자 눈으로 점검을 Claude·Codex·agy·OpenCode 중
  누가 어떤 모델과 추론으로 할지, 코딩을 맡길 Claude 모델과 추론, 언제 할지(큰 일만·항상·안 함), Jev에게 맡길지와 Jev가 못
  정했을 때의 추론, 한도와 넘었을 때 할 일. 고른 것이 Claude에게 가려면 **연결하기**를 한 번 눌러야 함: `~\.claude\settings.json`의
  `SessionStart`와 `UserPromptSubmit`에 한 줄씩 들어감(고치기 바로 전 것은 옆에 `settings.json.before-mine`으로 남음). 켜 둔
  Claude Code에는 바꾼 뒤 처음 하는 말과 함께 한 번 전해짐(무엇을 받았는지는 설정 옆 `orchestration` 폴더에 세션마다 작은 파일로,
  한 달 뒤 지움). mine 밖에서 켠 Claude에는 아무 말도 하지 않음. **mine을 지우기 전에는 연결 끊기**를 누르기(그 두 줄만 빠짐).
  이름에 `mine-orchestration`이 든 훅을 직접 만들어 쓰고 있으면 mine은 말하지 않고, 그 훅이 읽는 설정만 보여 줌: 이때는 새로
  켜거나 `/clear`한 Claude부터이고, 바뀌기 전 설정으로 일하는 세션이면 왼쪽 아래에 그렇게 나옴. "이 설정으로 바꾸기"를 누르면
  그 훅은 `settings.json.own-hook`에 적어 두었다가 연결을 끊을 때 되돌림. 없는 도구를 고르면
  Claude가 대신하고, "있는 도구로 맞추기"가 한 번에 바꿔 줌. Jev는 headroom과 환경 변수 `OPENCODE_API_KEY`가 있어야 하고, 할
  일을 줄인 한두 문장이 Jev에게 감. Claude Code 2.1.139 이상이어야 함. 규칙은 Claude에게 하는 부탁이라 늘 그대로 지켜지는 것은 아님.
- **칸**: 둥근 카드와 머리줄 — 셸·에이전트 이름, 기본이 아닌 계정, 시작 폴더, git 브랜치(`.git/HEAD`만 읽음,
  git 실행 안 함. mine이 앞에 있는 동안 3초마다 다시 읽어 `git switch`가 바로 보임, 뒤에 있으면 쉼, 시작 폴더 기준),
  **CPU·메모리**(그 칸의 셸과 그 아래 프로세스. CPU는 PC 전체 대비 = 작업 관리자 기준, 메모리는
  작업 관리자 "메모리" 열과 같은 전용 작업 집합). 칸마다 작업 개체(job)에 넣어 이미 끝난 하위 프로세스의 CPU까지
  셈. 스스로 작업 개체를 빠져나간 프로그램(agy 등)도 누가 켰는지로 찾아 함께 셈. 3초마다, mine이 앞에 있고 최소화가
  아닐 때 보이는 칸만 잼.
- **칸의 프로그램 목록**: 머리줄의 CPU·메모리를 누르거나 팔레트의 "이 칸의 프로그램 보기". 이름, 연 포트(`:3000`),
  메모리(큰 순), 켜진 시간, 끝내기(물어본 뒤, 그 프로그램이 켠 것까지). 셸과 그 칸의 AI, 다른 mine 창은 여기서 끝낼 수
  없음. 같은 이름이 5개 이상이면 한 줄로 묶어 "쌓임"(누르면 하나씩), 켠 쪽이 끝났는데 10분 넘게 혼자 남은 것은 "남음".
  열 때와 새로고침할 때만 읽고, 명령줄은 읽지 않음(비밀번호·키가 있을 수 있음).
- **칸을 닫은 뒤 남은 프로그램**: 칸은 바로 닫히고, 4초 뒤에도 창 없이 켜져 있는 프로그램이 있으면 오른쪽 아래 알림이
  이름과 포트를 알려 줌(끝내기 / 그대로 두기, 답이 없으면 30초 뒤 사라지고, 창을 닫을 때 다시 말해 줌). 창을 닫을 때는 남을 수 있는 프로그램이 있으면
  먼저 물어봄(취소 / 프로그램도 끝내고 닫기 / 닫기).
- **아래 상태줄**(기본은 숨김. 설정 → 일반 "아래 상태줄"·팔레트에서 펼친 사이드바일 때만·항상): 그 칸의
  Claude·Codex 계정과 사용량(막대·%·초기화까지 남은 시간, 주간, GPT 초기화권 개수), agy 사용량, 새 탭 계정이 다르면
  "→ 새 탭 …", API 키 변수가 있으면 ⚠, 쓰는 ConPTY 버전. 상태줄이 안 보일 때 ⚠는 그 도구의 사용량 고리에.

## 터미널

- 탭: 새 탭·닫기·가운데 클릭 닫기, 끌어서 순서 바꾸기, 두 번 클릭으로 이름 바꾸기, 새 출력(파랑)·벨(노랑) 점.
- 분할: 오른쪽·아래, 분할선 끌기, Alt+방향키로 칸 이동, Alt+Shift+방향키로 크기.
- 복사·붙여넣기: Ctrl+C(선택 있으면 복사, 없으면 중단), Ctrl+V, 우클릭(복사 또는 붙여넣기 / 메뉴), 선택 즉시
  복사(설정), 여러 줄 붙여넣기 확인(설정). 파일을 끌어 놓으면 경로.
- 찾기(Ctrl+Shift+F: 개수·대소문자·정규식), 우클릭 메뉴의 최근 출력 복사·터미널 초기화.
- mine이 뒤에 있을 때 벨이 울리면 작업표시줄 깜빡임(설정), 뒤에 있을 때는 커서 깜빡임 멈춤.

## 에이전트 탭

- 탭이 많아 위 줄이 모자라면 단계대로 자리를 내줌: 사용량 칩 글자 숨김 → 칩 하나로 합침(가장 찬 고리와 개수, 누르면
  전체 목록에서 그 계정으로 새 탭) → 탭을 고르게 줄임(96px까지) → "▾ N"으로 안 보이는 탭 목록. 창 크기·탭 수·제목이 바뀔 때만
  재고(제목은 0.3초에 한 번), 돌아갈 땐 16px 여유가 있어야 해서 경계에서 깜빡이지 않음.
- Claude Code·Codex·agy·OpenCode를 셸 없이 탭에서 바로 실행: 펼친 사이드바의 시작 단추, 홈의 "새 세션", 명령 팔레트,
  사용량 고리 클릭(Shift는 분할). 프로그램은 PATH와 각 도구의 보통 설치 폴더에서 찾고, npm의 `.cmd`는
  `cmd.exe /d /s /c`로 실행, `.ps1`은 쓰지 않음.
- 상태는 화면에 나온 도구 자신의 글자와 사용자가 친 키로만 읽음(도구에 훅을 걸지 않음): **작업 중·확인 대기·
  끝남·종료됨**. 출력이 잠시 멈췄을 때만 확인하고, 모든 에이전트가 쉬면 타이머도 멈춤.
- 1분이 넘으면 걸린 시간을 붙임: "작업 중 3분"(요청부터, 중간 질문 포함), "확인 대기 12분"(질문부터),
  "1시간 5분". "끝남"은 마우스를 올리면 걸린 시간. 분이 바뀔 때만 다시 그리고(타이머 하나), mine이 뒤에 있으면 쉼.
- 보고 있지 않은 칸이 확인을 기다리거나 끝나면 알림과 작업표시줄 깜빡임. 탭·칸 머리줄·사이드바·홈에 같은 상태.
- 시작하지 못하면(프로그램 없음 등) 칸에 이유를 쓰고 종료됨으로 표시.
- 에이전트를 저절로 켜는 일은 없음(토큰을 쓰므로). 다시 켤 때 에이전트 탭은 "새로 시작"·"셸로 열기" 단추가 있는 빈 칸으로 돌아옴.

## 사이드 채팅

- 오른쪽 채팅 창(**Ctrl+Shift+L**, 탭 줄의 말풍선 단추, 팔레트): Claude 또는 Codex와 말풍선으로 대화. 지금 작업 공간의 폴더와
  계정으로, 첫 메시지를 보낼 때 시작(창을 열기만 해서는 아무것도 안 뜸). 답은 흘러나오며 그려지고(문단·코드·목록·링크만,
  HTML은 그대로 글자로), 도구 사용은 한 줄씩, 권한 질문은 카드(한 번 허용·거절), 질문은 선택지 카드. 일하는 중에는 보내기 단추가
  중지. 창을 닫으면 프로그램이 끝나고(메모리 0), 다시 보내면 같은 대화를 이어 감(Claude `--resume`, Codex `thread/resume`).
  Claude/Codex를 바꾸거나 `+`는 새 대화.
- Claude는 `claude -p`의 JSON 줄 모드(`--input-format/--output-format stream-json`, 권한은 `--permission-prompt-tool stdio`),
  Codex는 `codex app-server`(읽기 전용 샌드박스, 쓰기·명령은 카드로 물음). mine은 줄만 나르고 도구에 훅·플러그인·설정을 더하지
  않음. 비밀 질문(비밀번호 등)은 보여 주지도 답하지도 않음. Aynx 사이드 채팅(MIT)을 따라 만듦.

## 파이프라인 패널

- 오른쪽 패널(탭 줄의 세 점 단추, 팔레트 "파이프라인", 단축키는 비어 있음 — 설정에서 지정): mine 탭의 Claude Code가 하는
  일을 Claude·ChatGPT·Gemini가 단톡방처럼 이야기함. Claude Code 세션 하나가 방 하나. 사이드 채팅과는 한 번에 하나만 열림.
- 방 이름은 세션 이름(Claude Code에서 `/rename`으로 바꾸면 2초 안에 따라감). 켜진 방에는 그 칸의 자리(`2번째 탭 · 왼쪽`)와
  `지금 칸` 표시가 붙고, 방 안의 `칸으로`를 누르면 그 칸으로 감. 끝난 세션의 방은 아래 `지난 방`에 모임.
- **OpenCode가 연결됐을 때만 이야기함.** 따로 깔 스크립트는 없음. 연결하기: `winget install Anomaly.OpenCode`, 그다음
  `opencode auth login`, 패널에서 "다시 확인". 연결 전에는 할 일을 알려 주는 카드만 보이고 아무것도 기록하지 않음.
- 하는 법: 패널이 열려 있는 동안만 그 Claude Code의 세션 기록(`~\.claude\projects`)에서 새로 늘어난 줄을 보고(1초마다 크기만
  확인), 부탁받은 때·다른 AI에게 맡긴 일(`codex exec`, `agy -p`, `gemini -p`)이 끝난 때·차례가 끝난 때 OpenCode에 대사를
  물음. 그 일로 Claude가 사용자에게 한 말이 있을 때만 묻고, 대사는 그 말과 내용이 같아야 함. 도중에는 Claude와 일을 끝낸 AI만,
  보고가 나오면 다른 AI도 한 줄 보탬. 긴 일은 4분마다 한 번. 1시간에 60번, mine을 한 번 켠 동안 400번까지. 패널을 닫으면 읽기도 묻기도 멈춤.
  답을 빨리 받으려고 모델에 생각을 줄여 달라고 함(`모델#low`, 그런 것이 없는 모델은 그대로). 패널을 닫은 동안 끝난 일은 보내지
  않음(열 때 아직 하는 중이거나 끝난 지 30분이 안 된 마지막 차례만 이야기함).
- **OpenCode로 가는 것**: 부탁한 말의 앞부분(160자), Claude가 마지막에 한 말의 앞부분(도중의 말 240자, 차례를 마친 보고 700자)과
  끝에 물은 것(220자), 바로 앞 차례의 같은 것(부탁 120자, 보고 300자, 물은 것), 고친 파일 이름, 누가 무엇을 맡아 얼마나
  걸렸는지, 방의 직전 대사. 코드·명령·파일 내용은 보내지 않고, 비밀번호·키·메일·전화번호로 보이는 것과 사용자 폴더 이름은
  가림(모양을 보고 가리는 것이라 완벽하지는 않음). 무료 모델은 보낸 글을 학습에 쓸 수 있으니 민감한 일에는 끄기를 권함.
- OpenCode는 도구를 모두 막은 에이전트로 빈 폴더(`data\pipeline\opencode`)에서 돎. 그래도 도구를 쓰려 하면 그 답을 버리고 멈춤.
- 설정 › 오케스트레이션 › 단톡방: 켜고 끄기(`progress_chat`), 대사 모델(`chat_model`, 비우면 작은 DeepSeek 모델을 알아서 고름.
  그런 모델이 없으면 고르지 않고 물어봄).
- 대사는 AI들이 직접 한 말이 아니라 OpenCode가 실제로 한 일을 보고 지은 것. 방 맨 위에 그렇게 적혀 있음.
- 기록은 `data\pipeline\events.jsonl`. 다른 곳에 두려면 환경 변수 `NOOK_PIPELINE_EVENTS`에 파일 경로. 직접 만든 스크립트가 같은
  파일에 `task_id`(와 `session`)를 붙여 한 줄씩 남겨도 방이 됨. 스크립트가 쓰는 세션의 방에는 mine이 끼어들지 않음.
  브리프·답 파일은 기록이 이름을 댄 것만, 펼칠 때만 읽음(256KB까지, 마크다운).
- 방은 인스타 DM처럼: 에이전트 말풍선은 왼쪽(같은 사람 연속은 붙임, 이름은 첫 줄 위·그림은 끝 줄 옆), 내 말은 오른쪽,
  Jev 결정은 가운데 작은 글, 10분 넘게 떨어지면 시각 줄. 색은 테마 변수만, 움직이는 것 없음.
- **방에서 보내기**: mine 탭에서 돌고 있는 Claude Code의 방이면(시작 줄에 `pane`·`mine_run`·`claude_pid`)
  아래 입력칸으로 보낸 말이 그 탭의 Claude Code 입력창에 `(단톡방) …`으로 붙여 넣어지고 Enter까지 쳐짐(여기서 친 것과
  같음). 그 Claude(claude.exe, 그 pid)가 그 탭에서 앞에서 돌고 있고, 그 탭에서 뒤에 시작한 작업이 없을 때만 — 아니면
  아무것도 안 치고 이유를 보여 줌. 보낸 말은 `actor: "user"` 줄로 events.jsonl에(스크립트와 같은 뮤텍스).
  Claude 입력창에 쓰다 만 글이 있으면 그 뒤에 붙어서 같이 감.
- 사진: Ctrl+V, 사진 단추, 패널에 끌어다 놓기. PNG·JPG·GIF·WebP 10MB까지, `data\pipeline-images`에 저장, Claude에는
  경로로 감. 보내기 전에 뺀 사진은 지움.

## 작업 공간

- 폴더 하나 = 작업 공간 하나. `+`로 Windows 폴더 선택 창에서 추가, 그 안의 새 탭·분할은 그 폴더에서 시작.
- 바꾸면 탭 줄이 그 작업 공간 것으로 바뀌고 다른 작업 공간의 셸·에이전트는 계속 돎. 우클릭: 이름 바꾸기·경로
  복사·목록에서 빼기.
- 다시 켜면 작업 공간·사이드바 상태·작업 공간별 계정이 돌아오고(`workspaces.json`), 탭은 없이 홈에서 시작.
- 작업 공간마다 새 탭에 쓸 Claude·Codex 계정을 따로 기억. 새 작업 공간은 마지막으로 고른 계정으로 시작.

## 계정·사용량·한도 초기화권

- 목록은 Headroom의 `accounts.toml`(`[[claude]]`·`[[codex]]`)과 같이 씀. 파일이 없으면 도구마다 기본 폴더 하나.
  사용량 고리를 우클릭(또는 상태줄의 계정 단추, 설정 → 계정)해 고른 계정으로 **지금 작업 공간의 새 탭**이 열림
  (`CLAUDE_CONFIG_DIR`, `CODEX_HOME`). 계정을 고르면 그 작업 공간의 열린 PowerShell 탭도 다음에 `claude`·`codex`를
  칠 때 그 계정으로 뜸(탭을 열 때 PowerShell의 명령 찾기 훅을 걸어, 이름이 claude·codex면 실행 직전에
  `data\accounts\live\<작업 공간>.json`의 폴더 변수를 넣음. 명령은 감싸지 않고 프롬프트도 안 건드림). 이미 돌고 있는
  프로그램과 에이전트 탭은 처음 계정 그대로. 고리·홈·상태줄은 지금 작업 공간의 계정을 보여 줌. 계정 추가는 폴더를 만들고 공식 로그인을 새 탭에 한 번 띄움.
- 사용량(5시간·주간)은 Headroom(`headroom status --json --offline`)이 모은 값을 1분에 한 번 읽어 보여 줌(최소화 중
  쉼). Headroom이 없으면 표시하지 않음.
- **OpenCode Go**: `OPENCODE_API_KEY`가 있으면 공식 사용량 주소(`opencode.ai/inference/go/v1/usage`)에 1분에 한 번
  물어 5시간·주간·월간을 보여 줌. Windows의 curl.exe를 창 없이 쓰고 키는 명령줄이 아니라 표준 입력으로 넘김.
  OpenCode 자신의 로그인 파일은 읽지 않음.
- **GPT 초기화권**: Codex 자신의 app server(`codex app-server`, 창 없이 짧게)에 `account/rateLimits/read`로
  물어 개수·가장 빠른 만료일·지금 5시간/주간 값을 받음. 켠 뒤 5초, 그 뒤 15분마다, Codex 고리에 마우스를 올릴
  때(1분에 한 번까지), 최소화 중에는 쉼. Codex 고리 카드에 "초기화권 1개 · 12/26까지". Codex가 읽은 값이
  Headroom 값보다 새로우면 그것을 보여 줌(초기화가 바로 보임). 우클릭 메뉴 **초기화권 쓰기** → 한 번 더 묻고
  `account/rateLimitResetCredit/consume`(새 idempotency 키) → 결과 알림. 한 번에 하나만.
- **Claude 한도 초기화**: 남은 개수를 읽을 공식 경로가 없음(상태줄 JSON·문서에 없음). 우클릭 메뉴 **한도 초기화 ·
  새 탭에서 /limit-reset**이 새 Claude 탭을 열고, 입력할 수 있게 되면 `/limit-reset`을 한 글자씩 넣음. 질문 화면
  (폴더 신뢰 등)이 떠 있거나 사용자가 먼저 쳤거나 1분 안에 준비되지 않으면 넣지 않음. 개수·결과는 Claude 화면에.

### 계정 폴더가 하는 일, 하지 않는 일

- 새 계정 폴더(`data\accounts\…`)는 기본 폴더의 설정을 같이 씀: skills·agents·plugins·projects(메모리) 등은
  정션, `settings.json`은 키별로 맞춤(기본 폴더가 바꾼 키만, 계정에서 바꾼 `/model` 등은 유지), 그 밖 파일은
  기본 쪽이 바뀌었을 때만 복사, `CLAUDE.md`는 `@~/.claude/CLAUDE.md` 한 줄, `.claude.json`은 처음에 `projects`만.
- **로그인 정보(`.credentials.json`, `auth.json`)는 읽지도 복사하지도 쓰지도 않음.** 초기화권도 Codex가 자기
  로그인으로 묻고 씀. 한도가 차도 계정을 저절로 바꾸지 않고, 초기화권도 사용자가 누를 때만 씀.
- mine이 만들지 않은 폴더(내용이 이미 있는 폴더)와 기본 폴더(`~/.claude`, `~/.codex`)는 건드리지 않음.
  계정 폴더를 지워도 정션 너머의 원본은 지워지지 않음(시험으로 고정).

## 설정·테마·명령 팔레트

- 설정 창(톱니, **Ctrl+,**): 일반·모양·터미널·단축키·계정·작업 공간. 바꾸면 바로 `settings.toml`에 저장(주석은
  그대로, 값은 Rust가 확인). 파일을 직접 고쳐도 저장하면 바로 적용, 잘못 쓰면 이전 설정 유지 + 알림.
- 테마(**Ctrl+Shift+,**, 설정 창의 모양 칸도 같은 조절): 어둡게·밝게·시스템, 색 테마 3묶음(선명: Azure·Tide·
  Phosphor·Volt·Ember·Iris, 클래식: Ocean·Forest·Sunset·Lavender·Rose·Amber·Slate, 흑백: White·Silver·Graphite —
  묶음을 누를 때마다 다음 것, 배경·판·글자·선·터미널 21색이 함께 바뀜, 옛 기본 파랑 = Ocean), 직접 고르기, 배경 그림에서
  뽑은 색(그림이 바뀌면 다시 뽑음), 터미널
  밝기(앱 따라·어둡게·밝게), 재질(단색·유리), 유리 판·터미널 바탕 불투명도(터미널 바탕은 0%까지, 0%면 배경 그림이 그대로 비침), 배경 그림(고르기, 지금 Windows
  바탕화면 그림, PNG·JPEG·WebP, 10MB·5120×2880까지, 데이터 폴더에 복사), 그림 위 어둡게(0~100%, 기본 40)·블러(0~20px)·
  배치(채움·맞춤·반복·가운데), 에이전트 그림(캐릭터·로고), "유리 느낌"(유리 + 반투명 터미널, 배경 그림이 없으면
  바탕화면 그림). 예전 설정의 `color = "aynx"`는 `azure`로 읽음. 색은 OKLCH로 만들고 글자는 바탕 대비 4.5:1
  이상(시험으로 고정).
- 명령 팔레트: **Ctrl+Shift+P**는 명령만, **Ctrl+Shift+K**는 명령·열린 탭·작업 공간 모두. 명령에서 Tab을 누르면
  새 단축키를 녹음.

### 기본 단축키 (전부 바꿀 수 있음, 목록은 Ctrl+Shift+/)

| 동작 | 키 |
|---|---|
| 새 탭 · 칸 닫기 | Ctrl+Shift+T · Ctrl+Shift+W |
| 다음·이전 탭 | Ctrl+Tab / Ctrl+PageDown · Ctrl+Shift+Tab / Ctrl+PageUp |
| 1~8번 탭 · 마지막 탭 | Ctrl+Alt+1~8 · Ctrl+Alt+9 |
| 오른쪽·아래로 분할 | Alt+Shift+= · Alt+Shift+- |
| 칸 이동 · 크기 | Alt+방향키 · Alt+Shift+방향키 |
| 복사 · 붙여넣기 | Ctrl+Shift+C / Ctrl+Insert · Ctrl+V / Ctrl+Shift+V / Shift+Insert |
| 찾기 | Ctrl+Shift+F |
| 한 화면 위·아래 · 맨 위·아래 | Shift+PageUp/PageDown · Ctrl+Shift+Home/End |
| 글자 크게·작게·처음대로 | Ctrl+= · Ctrl+- · Ctrl+0 |
| 설정 · 테마 | Ctrl+, · Ctrl+Shift+, |
| 명령 팔레트 · 모두 찾기 | Ctrl+Shift+P · Ctrl+Shift+K |
| 사이드바 펼치기·접기 | Ctrl+Shift+B |
| 사이드 채팅 | Ctrl+Shift+L |
| 단축키 보기 | Ctrl+Shift+/ |

터미널 초기화, 홈, Claude·Codex·agy 새 탭은 기본 키가 없음(셸이 쓰는 키를 빼앗지 않으려고). 필요하면 지정.

## 하나만 켜짐, 데이터 폴더

- 데이터 폴더는 `mine.exe` 옆 `data\`(환경 변수 `NOOK_HOME`으로 바꿈). 설정 `settings.toml`, 작업 공간
  `workspaces.json`, 창 위치 `window.json`, 계정 폴더 `accounts\`, WebView2 `webview\`.
- 데이터 폴더 하나에 mine 하나. 다시 켜면 떠 있는 창을 앞으로 가져오고(최소화면 되살림) 끝남. 앞의 mine이 아직
  뜨는 중이거나 닫히는 중이면 5초까지 기다림. 다른 화면(데스크톱·세션)에 떠 있어 닿을 수 없으면 5초 뒤 그냥 끝남.
  같은 폴더를 다른 경로(정션 등)로 가리켜도 같은 mine.
- 닫을 때 WebView2가 데이터 폴더를 놓을 때까지(보통 0.4~0.7초, 최대 3초) 기다린 뒤 끝남. WebView2가 폴더를
  아직 쓰고 있으면 켤 때 2초 동안 다시 해 보고, 그래도 안 되면 예비 폴더(`webview-1`~`3`)로 뜸.
- 페이지가 10초 안에 준비되지 않으면 창을 그냥 보여 줌(보이지 않는 mine이 남지 않게).
- 기록: 멈춤(패닉)은 `crash.log`, 그 밖은 `NOOK_LOG=1`일 때만 `nook.log`.

## 빌드·시험

```powershell
cargo build --release          # target\release\mine.exe (약 3.0MB)
& scripts\get-conpty.ps1 -Dest target\release   # 새 ConPTY를 exe 옆에 (아래)
& scripts\get-assets.ps1 -Dest target\release   # Pretendard 글꼴(OFL)을 exe 옆 assets\에. 없으면 Segoe UI
cargo build --release --example privws         # measure.ps1이 쓰는 메모리 읽기 도구
cargo test --release           # Rust (단위 + PTY 핸들)
node --test ui/tests/*.mjs     # 페이지 (화면 없는 부분)
```

`NOOK_UI_DIR=<폴더>`이면 페이지를 exe 대신 그 폴더에서 읽음(다시 빌드하지 않고 고칠 때). `ui/`에 파일을 더하면
`src/assets.rs` 목록에도 넣어야 함(`cargo test`가 확인).

화면 시험은 보이지 않는 데스크톱에서 돌립니다(사용 중인 화면에 창이 뜨지 않음). 에이전트는 진짜 대신
`tests\fixtures`의 가짜를 씀(네트워크·토큰 없음):

```powershell
& scripts\hidden-run.ps1 -Exe target\release\mine.exe -ArgLine '--smoke=drift --smoke-out=D:\x\drift.json' -Env @{ NOOK_HOME = 'D:\x' }
```

| 시나리오 | 보는 것 | 따로 필요한 것 |
|---|---|---|
| `drift` | 입력 줄 밀림 20회, 타자 반응 | |
| `tabs`, `ui`, `look`, `palette`, `themes` | 탭·분할, 화면 조각, 스크린샷, 팔레트, 테마·그림·에이전트 그림 | `themes`: `NOOK_SMOKE_WALLPAPER=<그림>`, `NOOK_SMOKE_DESKTOP_WALLPAPER=<그림>`, 가짜 에이전트 |
| `churn<N>` | 탭 N번 열고 닫기 → 핸들·GDI·USER·셸 | |
| `flood` | 대량 출력, 그 중 Ctrl+C | |
| `procmon` | 칸 CPU·메모리 | |
| `accounts` | 계정 추가·고르기·새 탭 환경 변수, 작업 공간별 계정 | `scripts\smoke-accounts.ps1`(가짜 홈·Headroom·둘째 폴더) |
| `workspaces-a` → `workspaces-b` | 저장 → 복원 | 빈 `NOOK_HOME`, `NOOK_SMOKE_WORKSPACES=1`, `NOOK_SMOKE_PICK=<폴더>` |
| `agents` | 에이전트 상태 읽기 | `NOOK_AGENT_CMD_CLAUDE/CODEX/AGY/OPENCODE` = 가짜 에이전트 |
| `agent-fail` | 시작 실패 표시 | `NOOK_AGENT_CMD_CODEX` = 없는 exe |
| `resets` | GPT 초기화권 표시·쓰기, Claude `/limit-reset` 입력 | `NOOK_SMOKE_RESETS=1`, `NOOK_CODEX_APP_SERVER=node tests\fixtures\fake-codex-app-server.mjs`, `FAKE_RESETS_STATE=<파일>`, 가짜 Claude |
| `ime` | 한글 입력기 순서 재현: 두 번 보내기 막기, 창 떠날 때 조합 중 글자 | 없음 |
| `branch` | 앞에 있는 동안 브랜치 바뀜 표시, `.git` 지우면 사라짐 | 저장소 밖 폴더에 `.git\HEAD`(main)를 만들고 `settings.toml`의 `start_dir`로 |
| `statusbar` | 상태줄 설정·팔레트 전환, ⚠가 고리로 옮김 | `ANTHROPIC_API_KEY=<아무 값>` |
| `chat` | 사이드 채팅: 답·권한·질문 카드·중지·이어 하기, Codex, 비밀 질문 | `NOOK_CHAT_CMD_CLAUDE=node tests\fixtures\fake-claude-chat.mjs`, `NOOK_CHAT_CMD_CODEX=node tests\fixtures\fake-codex-chat.mjs` |
| `pipeline` | 파이프라인 패널(단톡방): 작업 목록·안 읽음 점·말풍선·입력 중 표시·브리프 읽기·채팅과 번갈아·닫으면 읽기 멈춤 | `NOOK_PIPELINE_EVENTS=<tests\fixtures\pipeline\events.template.jsonl의 {DIR}를 그 폴더로, {NOW}를 지금 시각(yyyy-MM-dd HH:mm:ss)으로 바꾼 파일>` |
| `talk`(mine-native) | 단톡방이 스크립트 없이 이야기함: 연결 전·후, 가려서 보내기, 셋의 대사, 실패하면 쉼, 닫으면 멈춤, 바꾼 이름과 칸 자리 | `native\scripts\regress.ps1 -Only talk`(가짜 Claude와 `tests\fixtures\fake-opencode.mjs`) |
| `tracks`(mine-native) | 오케스트레이션 표시: 기본은 꺼짐, 켜면 설정에 남음, 두 모양, 칸을 옮기면 그 세션 것으로, 셸·홈에서는 모두 합쳐서, 누가 정했는지, 끄면 남는 것 없음 | `native\scripts\regress.ps1 -Only tracks`(가짜 Claude 두 개) |
| `orchestration`(mine-native) | 오케스트레이션 설정: 누르기 전에는 Claude Code 설정을 안 건드림, 연결하면 두 줄만, 고른 것이 규칙과 왼쪽 아래 줄에 바로, 켜 둔 세션에는 한 번만, 끊으면 파일이 처음 그대로, 직접 만든 훅이 있으면 두 번 말하지 않음 | `native\scripts\regress.ps1 -Only orchestration`(가짜 홈) |
| `idle3` | 탭 3개로 쉬기(끝나지 않음) | `scripts\measure.ps1`용 |

시험 실행은 사용량(`NOOK_SMOKE_USAGE=1`)과 초기화권(`NOOK_SMOKE_RESETS=1`)을 켤 때만 읽음. 창 없이 확인하는
명령도 있음: `mine.exe --usage-out=<파일>`(Headroom 사용량), `mine.exe --resets-out=<파일>`(GPT 초기화권, 읽기만).

```powershell
& scripts\measure.ps1 -Exe target\release\mine.exe -ArgLine '--smoke=idle3' -SettleSec 20 -IdleSec 30
```

## ConPTY

`mine.exe` 옆에 `conpty.dll`이 있으면 그것을, 없으면 Windows 내장 ConPTY를 씁니다.
`scripts\get-conpty.ps1 -Dest <폴더>`는 Microsoft가 Windows Terminal용으로 내는 패키지
(`Microsoft.Windows.Console.ConPTY` 1.25.261109001, MIT)를 받아, nuget.org가 공개한 SHA-512와 Microsoft 서명을
확인한 뒤 `conpty.dll`·`OpenConsole.exe`(x64)를 넣습니다. 저장소에는 넣지 않습니다.

Windows 10 내장 ConPTY는 열고 닫을 때마다 핸들 1개를 남기고(mine 없이 ConPTY만 20번 열고 닫아도 +20,
`tests/pty_handles.rs`) 대량 출력이 느립니다. 새 ConPTY를 쓰면 xterm.js에도 Windows 11 수준(빌드 22621)으로
알려 줄 넘김 보정을 끄고 크기 바꿀 때 다시 줄을 맞춥니다.

## 잰 값 (Windows 10 19045, i7-10700K, 릴리스, 새 ConPTY)

지금 판(12/09: 홈·띠·에이전트·초기화권까지), 탭 3개로 30초 쉬며 두 번 잼:

| 항목 | 값 |
|---|---|
| 실행 파일 | 3.0MB (+ conpty.dll 0.1MB, OpenConsole.exe 1.1MB) |
| 메모리 합계 | 170~175MB = mine 3.2MB + WebView2 101~107MB + 셸·OpenConsole 65MB |
| 쉬는 CPU(30초) | mine 0ms, WebView2 0.30~0.47초, 셸 16~47ms |
| 다시 켤 때 첫 화면 | 0.17초, 1.3초 (두 번 잼) |
| GPT 초기화권 한 번 읽기 | 0.77초, 15분에 한 번 (끝나면 Codex 프로세스가 남지 않음) |

셸(pwsh) 메모리가 잴 때마다 흔들려 합계는 ±10MB 차이가 납니다. 12/08에 잰 터미널 값:

| 항목 | 새 ConPTY | 내장 ConPTY |
|---|---|---|
| 타자 반응(입력→화면) | 중간 5ms | 중간 5ms |
| 입력 줄 밀림 20회 | 0 | 0 (OSC 133을 넣어도 0) |
| 대량 출력 10.2MB | 초당 3.8~6.2MB, 화면 멈춤 최대 16ms | 초당 0.8MB, 최대 37ms |
| Ctrl+C (대량 출력 중) | 0.25초 이내 (프롬프트 확인 대기 0.2초 포함) | 0.23~0.25초 |
| 탭 20~30번 열고 닫기 | 핸들 -1, GDI·USER·셸·스레드 그대로 | 핸들 +1/탭(내장 ConPTY), 나머지 그대로 |

판마다(탭 3개, 쉬는 중):

| 판 | 메모리 합계 | WebView2 | 쉬는 CPU(30초, WebView2) |
|---|---|---|---|
| v1 (12/08) | 153MB | 85MB | 0.61초 |
| v2 카드·머리줄·CPU·메모리 (12/08) | 170~174MB (Pretendard 글꼴 몫 약 +8MB) | 102~103MB | 0.17~0.31초 |
| 지금 (12/09) | 170~175MB | 101~107MB | 0.30~0.47초 |

## 알려진 한계

- WebView2 런타임이 필요(Windows 10/11에 보통 있음).
- 한글 입력, 실제 계정 로그인, 최소화된 창 되살리기·앞으로 가져오기는 사람이 직접 확인해야 함(자동 시험은
  숨은 화면 안의 동작까지).
- 진짜 GPT 초기화권 쓰기와 진짜 Claude Code의 `/limit-reset`은 시험하지 않음(시험하면 실제로 써 버림). 시험은
  가짜 Codex 서버와 가짜 Claude로만.
- Claude 초기화권 개수는 보여 줄 수 없음(공식 경로 없음).

## 라이선스

MIT. 함께 들어 있는 xterm.js와 부가 기능의 고지는 [THIRD_PARTY.md](THIRD_PARTY.md).
