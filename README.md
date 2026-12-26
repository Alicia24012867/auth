# 登录服务 auth.nymphilia.com

nymphilia.com 这个域名下所有需要登录的网页都在这里登录：应用用标准的 OpenID Connect 接入，博客和 wiki 这样只有静态文件的网站，由它直接代为回答（见[没有后端的网站](#没有后端的网站)）。它用 Rust 写成一个静态程序：页面和数据库的升级步骤都编在里面，镜像里除了它只有一份 CA 证书。数据存在 SQLite 里。

## 怎么登录

| 方式       | 这台设备记住多久                                              | 管理页 |
| ---------- | ------------------------------------------------------------- | ------ |
| 通行密钥   | 一年                                                          | 能进   |
| 邮箱密码   | 勾选“Keep me signed in”是一年，否则到关闭浏览器，最多 12 小时 | 不能进 |
| 一次性链接 | 一年                                                          | 不能进 |
| 可信网络   | 12 小时，离开这个网络就失效                                   | 不能进 |

- **一次性链接**：管理员在 `/admin` 邀请某人时生成，有效期 1、7 或 30 天；给已经在的人再生成一个，有效期 7 天；给管理员的只有 1 天。对方打开后可以创建通行密钥，也可以设置登录邮箱和密码；做完一样，页面会接着建议另一样，以后用哪种都能登录。管理员的链接只能创建通行密钥，密码可以之后再加。只打开链接不算用掉，所以微信之类的预览不会让它失效。
- **通行密钥**属于 `nymphilia.com`。管理页只认 12 小时内用过的通行密钥，不管这个人是怎么进来的。
- **应用请求登录时**，已经记住此人的设备直接回到应用，不再询问。
- 停用或删除某人、移除一台设备、换另一个人登录时，服务立刻通知相关的应用（back-channel logout），此人的令牌也马上失效。

### 可信网络：免登录的白名单

从白名单里的地址打开需要登录的网页，会直接以选定的那个人登录并跳转，中间没有登录页。

1. **哪些地址**：写在服务器的 `/srv/proxy/conf/auth-networks.caddy` 里，一行一个网络。真实地址只在服务器上，因为这个仓库是公开的；格式见 [deploy/auth-networks.example.caddy](deploy/auth-networks.example.caddy)。加入两台服务器之间私有网络的设备自动在内，不用改文件。改完执行：

   ```sh
   ssh nyc docker exec caddy caddy reload --config /etc/caddy/Caddyfile
   ```

2. **登录成谁**：在 `/admin/networks` 里选，也可以在服务器上执行 `docker exec auth auth network <名字>`；`off` 关闭整个功能。

要留意：这些网络里的每个人和每个程序都算作选定的那个人，包括共用 VPN 的人。所以这种登录不能进管理页，也不能改通行密钥、密码和邮箱。在这种网络里主动登出之后，12 小时内不会自动登录，登录页会先列出那个人，点一下就进来，也可以选“Use another account”。

服务只相信 Caddy 说的来源：Caddy 先删掉请求自带的 `X-Trusted-Network`，再按真实地址写上；每个请求还带着一把只有服务器上才有的钥匙（`auth-network.key`），别的容器冒充不了。

## 命令

在服务器上用 `ssh nyc docker exec auth auth <命令>` 执行：

```sh
auth bootstrap --name <你的名字>   # 第一次使用：建立管理员，打印一小时内有效的链接
auth link                          # 唯一的管理员的新链接，比如换了手机
auth link <名字或 id>              # 某个人的新链接
auth network [<名字或 id> | off]   # 查看或选定可信网络登录成谁
auth people                        # 列出所有人
```

## 管理页 `/admin`

- **People**：邀请人；每个人的登录方式、设备和最近的记录；停用、恢复或删除。名字、分组和登录邮箱在“Edit”里改。
- **Groups**（同一页）：默认有 admin、friends、family，可以再加。应用按分组决定谁能看什么。
- **Apps**：登记 OpenID Connect 应用，地址之类的在“Edit”里改。客户端密钥只显示一次；可以重新生成，旧的立刻失效。没有后端的网站也列在这里（“Built in”），它们在配置里设定。
- **Networks**：可信网络登录成谁。
- **Activity**：一年内发生的事，按日期排列。
- **Account**：自己的账户，和其他人看到的一样。登出也在这里。

## 应用怎么接入

登记后，应用需要知道这些：

- **配置信息**：`https://auth.nymphilia.com/.well-known/openid-configuration`，其中有各个端点的地址。
- **流程**：只有授权码流程，必须带 PKCE（S256）。保存密钥的应用用 HTTP Basic 发送客户端密钥（`client_secret_basic`）；不保存密钥的应用只靠 PKCE。
- **身份信息**：scope 用 `openid profile groups`。ID 令牌和 `/me` 都带 `sub`（不会变的 id）、`name` 和 `groups`。有登录邮箱的人，`email` scope 给出 `email`（没有发信验证过，所以 `email_verified` 为 false）。ID 令牌里的 `amr` 是登录方式：`passkey`、`password`、`link` 或 `network`。
- **令牌**：ID 令牌用 RS256 签名，公钥在 `/jwks`，和访问令牌一样有效 10 分钟。刷新令牌最长 30 天，也不会比这台设备的登录更久；每次刷新，应用都会得知停用和分组的变化。不保存密钥的应用每次刷新都会换一个新的刷新令牌，保存密钥的应用在它过了七成寿命后换新，所以每次都要存下回答里的那个。换下来的旧令牌再被使用，这次登录的全部令牌作废。
- **再确认一次**：`prompt=login` 或 `max_age` 让人重新出示通行密钥或密码，可信网络不算。
- **登出**：把用户送到 `/session/end`。那里可以选择只登出这个应用，或者全部登出。
- **back-channel logout**：服务把 `logout_token`（一个 JWT，带 `sub` 和 `sid`）POST 到应用登记的地址，应用验证签名后结束对应的会话。地址必须是公网的 `https://`，服务不向内网地址发请求。
- **本地开发**：登记为本机应用（native）时，跳转地址可以用 `http://localhost/…` 或 `http://127.0.0.1/…`，端口任意。

## 没有后端的网站

只有静态文件的网站也能有登录和私密内容：下面这些地址由这个服务代它回答。blog.nymphilia.com 和 wiki.nymphilia.com 就是这样，不用登记应用。

| 网站上的地址                         | 作用                                                                               |
| ------------------------------------ | ---------------------------------------------------------------------------------- |
| `GET /api/auth/login?next=/…/`       | 去登录，再回到 `next`；它只能是本站的路径                                          |
| `POST /api/auth/logout`              | 登出，回答 `{"redirect": "…"}`，页面再跳过去；这个浏览器在所有地方都退出           |
| `GET /api/me`                        | `{"user": null}`，或者 `{"user": {"id": …, "name": …, "groups": […], "admin": …}}` |
| `GET /api/private/document?path=/…/` | 一篇私密文章，原样来自网站的私有目录                                               |
| `GET /api/private/files/<名字>`      | 私密文章的图片和附件                                                               |

- **登录之后**，网站得到自己的 Cookie，它始终跟着那台设备：设备被移除、此人被停用、在别处登出，网站上也立刻失效。
- **在可信网络里**不用登录，直接就能看；在哪个网站上登出，12 小时内各处都算没登录，直到再次登录。
- **谁能看什么**写在私有目录的 `manifest.json` 里：等级从低到高排列，每个等级就是同名的分组，属于某一级的人能看这一级和更低的，管理员能看全部。没登录回答 401，等级不够回答 403。目录的格式见博客的[接口约定](https://github.com/Alicia24012867/Alicia24012867.github.io/blob/main/docs/api/README.md#私有目录)。每次请求都重新读，所以网站发布新版不用重启这里。

再加一个网站，要改两处：

1. `deploy/compose.yml`：在 `AUTH_SITES` 里写上 `<网址>=<私有目录>`，并把目录只读地挂进容器。
2. 网站的 Caddy 配置：把这些地址交给这个服务。用到的片段在 `deploy/auth.caddy` 里，所以 `Caddyfile` 要先引入它：

   ```caddy
   @auth path /api/auth/* /api/me /api/private/*
   handle @auth {
   	import auth_service
   }
   ```

网站后来有了自己的后端，后端也不用管登录。在转给它之前引入 `auth_reader`，请求里就写着读者是谁：

```caddy
handle /api/* {
	import auth_reader
	reverse_proxy blog-api:8080
}
```

| 请求头            | 内容                                                       |
| ----------------- | ---------------------------------------------------------- |
| `X-Reader-Id`     | 不会变的 id，和 ID 令牌里的 `sub` 一样；没登录就没有这个头 |
| `X-Reader-Name`   | 名字，UTF-8 的百分号编码                                   |
| `X-Reader-Groups` | 分组，用逗号隔开；一个分组也没有时，没有这个头             |

访客自己写的这几个头会先被删掉。后端相信它们，所以只能让 Caddy 连到它。

## 安全

- 数据库里没有能直接用的秘密：设备、链接、令牌和客户端密钥只存 SHA-256，密码存 Argon2id（64 MiB，3 遍）。
- 密码至少 10 个字符，常见的、容易猜的不收。邮箱不存在和密码不对，得到的回答一样，花的时间也一样。
- 同一个账户连错 5 次要等 15 分钟；以前登录成功过的浏览器单独计数，陌生人乱试不会把本人锁在外面。同一个地址 15 分钟内最多试 20 次密码。
- 改通行密钥、密码或邮箱之前，要在 15 分钟内出示过通行密钥或密码。没有人能删掉自己唯一的登录方式。改密码会让其他设备都退出。
- 管理员改这些之前只能出示通行密钥：否则知道密码的人可以先给自己加一把，再进管理页。一把都没有的管理员，比如刚被加进 admin 分组、只有密码的人，要用一次性链接创建第一把。
- 每一页都带严格的 CSP，没有内联的脚本和样式，禁止被嵌入；别的网站发来的表单一律拒绝；只回应自己的域名，和它代为回答的网站。
- 在网站上登录时，授权码一分钟内、只在开始登录的那个浏览器里有效；私密的内容不让浏览器和中途的缓存留给别人。
- 容器只读、没有特权，镜像里没有 shell。

## 本地开发

需要 Rust 1.100 或更新。

```sh
cargo run                # http://localhost:3000，数据在 data/，不进仓库
cargo run -- bootstrap --name <名字>
cargo test               # 页面、协议、数据库升级；用软件模拟通行密钥
cargo fmt && cargo clippy --all-targets
```

`e2e/` 用真实的 Chrome（带虚拟的通行密钥）和通过 OpenID 官方认证的客户端 [openid-client](https://github.com/panva/openid-client) 检查编译好的程序，需要 Node.js 24：

```sh
cargo build --all-targets && npm ci --prefix e2e && npm --prefix e2e test
```

`cargo run --example contract_issuer` 在本机替博客回答，带着几位已经登录的读者。博客仓库用它核对两边的[接口约定](https://github.com/Alicia24012867/Alicia24012867.github.io/blob/main/docs/api/README.md)。

| 环境变量              | 默认值                   | 作用                                                         |
| --------------------- | ------------------------ | ------------------------------------------------------------ |
| `AUTH_ISSUER`         | `http://localhost:3000`  | 服务自己的地址；服务器上是 `https://auth.nymphilia.com`      |
| `AUTH_RP_ID`          | issuer 的域名            | 服务、通行密钥和各网站所属的域名；服务器上是 `nymphilia.com` |
| `AUTH_HOME`           | `https://nymphilia.com/` | 从这里回到网站的去处                                         |
| `AUTH_RP_NAME`        | `nymphilia.com`          | 密码管理器里通行密钥旁和各页上显示的名字                     |
| `AUTH_PROXY_KEY_FILE` | 无                       | Caddy 那把钥匙的文件；没有它，可信网络不起作用               |
| `AUTH_SITES`          | 无                       | 代为回答的网站：`<网址>=<私有目录>`，用空格隔开              |
| `AUTH_DATA`           | `data`                   | 数据库和密钥所在的文件夹                                     |
| `PORT`                | `3000`                   | 端口                                                         |

用 `http://` 地址时，Cookie 不带 Secure 标记，也没有 `__Host-` 之类的前缀，只适合本地开发。

### 页面的样子

沿用 nymphilia.com 的配色与留白，简洁为先：登录后的页面直接铺在白底（深色下为深海蓝）上，以细线分隔；登录前则是在淡天蓝底上放一张白卡片。大标题（`h1`，包括账户页的人名）用 Playfair Display 斜体（`public/playfair-italic.woff2`，SIL Open Font License 1.1），其余文字一律用系统自带字体。没有图片、动画和标志。跟随系统的浅色或深色。页面上的话只说整个域名，不提哪一个应用，除非正是它请人登录。

每一页都是一列，由三样东西组成：

- **标题**：一句话说这是什么，必要时下面再有一行说明。最要紧的一件事是标题右边的按钮；顶部的标签页是纯文字，当前页用标题色配细蓝底线。
- **列表**：没有外框，每行一件东西或一件能做的事，行与行之间以细线分隔，文字与标题左对齐；分节的小标题用轻字。能点的行整行都能点，指针移上时略带淡色：右边有箭头的通往另一页，蓝字的是要做的事，红字的是彻底删除。
- **表单**：每张表单都有自己的一页，输入框带细边框，按钮在右下角。

登录前只有一张居中的卡片，带很轻的蓝影，标题和列表都在里面；手机上没有卡片，整页就是它。登录方式之间以细线隔开，选了密码才换成输入框；用密码登录过的浏览器，或者只有密码的人，一打开就是输入框。没有脚本时，两者之间是普通的链接（`?by=password`、`?by=other`）。

实心按钮每页最多一个，就是最可能要按的那个，其余按钮都是蓝字。进行到哪一步由按下的那一处自己说（`data-busy` 里的“Signing in…”）。出了什么错写在相关的输入框下面，密码框下面一直留着这个位置，所以按钮不会被推走；服务用 `Failure::Field` 说明是哪个输入框，不说就是密码框。

这些都在 `src/pages/parts.rs` 里：`title`、`part`（带小标题的列表）、`row`（一行）和 `field`（一个输入框）。颜色都在 `public/style.css` 的开头。

`public/` 里的文件，地址带着内容的哈希，浏览器长期保存，内容变了地址也变。新增文件时在 `src/web/assets.rs` 里登记。

## 数据

服务器上的 `/srv/auth/data` 里有两样东西，都只在服务器上，不进仓库：

- `auth.db`：SQLite 数据库（WAL 模式）。记录保留一年，过期的链接 30 天后删除。
- `keys.json`：签名密钥，第一次启动时生成。

数据库的升级步骤在 `migrations/`，启动时自动执行，只增加、不改动已有的步骤。第一版是用 TypeScript 写的，它的数据库原样接着用，那一版也还能打开升级后的数据库。

DigitalOcean 的 Backups 会把它们一起备份。丢了 `keys.json`，应用手里的令牌全部失效，大家需要重新登录；丢了 `auth.db`，需要重新邀请所有人。

## 发布

`.github/workflows/deploy.yml` 对每次推送 `main` 和每个拉取请求做同样的检查；只改了 Markdown 文件的推送不运行。

1. **test**：格式、clippy、全部测试，再用 Chrome 和认证过的客户端走一遍。
2. **image**：构建镜像 `nymphilia/auth:<提交号>`，用服务器上同样的 compose 文件和 Caddy 配置预演一次（`deploy/rehearse.sh`）：从可信网络直接进来，从别处进不来，冒充的也进不来，在它代为回答的网站上也一样。镜像保存为这次运行的附件 `image`，保留 14 天。
3. **publish**：只在 `main` 上，而且仓库有 Actions secret `VPS_DEPLOY_KEY` 时，把镜像交给服务器。服务器确认包里只有这一个镜像，载入并启动它，最多等 90 秒，直到健康检查通过；不健康就自动退回上一版。

没有 `VPS_DEPLOY_KEY` 时手动交付，拉取请求里的镜像也可以：

```sh
gh run download <运行编号> --repo Alicia24012867/auth --name image
ssh nyc /srv/site/bin/image auth <40 位提交号> < image.tar.gz
```

这把部署密钥在服务器的 `~/.ssh/authorized_keys` 里用 `restrict,command="/srv/site/bin/deploy auth"` 限制：只能交付登录服务的镜像，不能登录，也不能发布别的东西。

### 回滚

```sh
ssh nyc /srv/site/bin/activate auth                    # 列出保留的镜像，* 是当前在线的
ssh nyc /srv/site/bin/activate auth <40 位提交号>      # 切回这一个；不健康时自动退回
```

服务器保留最新的 3 个镜像，外加在线的那个。

### 服务器上的文件

| 仓库里                               | 服务器上                              | 作用                                                                         |
| ------------------------------------ | ------------------------------------- | ---------------------------------------------------------------------------- |
| `deploy/compose.yml`                 | `/srv/auth/compose.yml`               | 容器                                                                         |
| `deploy/auth.caddy`                  | `/srv/proxy/conf/auth.caddy`          | HTTPS、HSTS、压缩，辨认可信网络，把请求转给容器；其他网站用的片段            |
| `deploy/auth-networks.example.caddy` | `/srv/proxy/conf/auth-networks.caddy` | 可信网络的地址；真实的那份只在服务器上                                       |
| —                                    | `/srv/proxy/conf/auth-network.key`    | Caddy 出示给服务的钥匙，权限 0400                                            |
| —                                    | `/srv/site/private/`                  | 主页和 wiki 的私有目录，随博客发布，只读地挂进容器；公开的网站文件里没有它们 |

页面的安全头由服务自己设置。这些文件改动后不会自动同步，需要手动复制到服务器再生效：

```sh
scp deploy/compose.yml nyc:/srv/auth/ && ssh nyc docker compose -f /srv/auth/compose.yml up -d
scp deploy/auth.caddy nyc:/srv/proxy/conf/ && ssh nyc docker exec caddy caddy reload --config /etc/caddy/Caddyfile
```

钥匙只需要生成一次。要换新的，先删掉旧的，再重启登录服务：

```sh
ssh nyc 'cd /srv/proxy/conf && rm -f auth-network.key && umask 377 && openssl rand -hex 32 > auth-network.key && docker restart auth'
```

接收镜像、切换版本的脚本（服务器上 `/srv/site/bin/` 里的 `deploy`、`image` 和 `activate`）和博客后端共用，放在博客仓库的 [deploy/](https://github.com/Alicia24012867/Alicia24012867.github.io/tree/main/deploy)。

## 代码

| 位置                                                                     | 内容                                                    |
| ------------------------------------------------------------------------ | ------------------------------------------------------- |
| `src/main.rs`、`src/config.rs`                                           | 启动、退出和服务器上用的命令；从环境变量读取配置        |
| `src/web/`                                                               | 登录、账户和管理的请求；安全头、跨站检查、来源和 Cookie |
| `src/pages/`、`public/`                                                  | 页面的样子：HTML、样式和脚本                            |
| `src/oidc/`                                                              | OpenID Connect：授权、令牌、登出和签名密钥              |
| `src/sites/`                                                             | 代没有后端的网站回答：登录、登出、读者是谁、私密文章    |
| `src/people.rs`、`devices.rs`、`links.rs`、`passkeys.rs`、`passwords.rs` | 人和分组、设备、一次性链接、通行密钥、密码              |
| `src/apps.rs`、`events.rs`、`limits.rs`、`db.rs`、`secrets.rs`           | 登记的应用、记录、次数限制、数据库、哈希和随机数        |
| `migrations/`                                                            | 数据库的升级步骤                                        |
| `tests/`、`e2e/`                                                         | 用 Rust 写的测试；用 Chrome 和认证过的客户端做的检查    |
| `examples/contract_issuer.rs`                                            | 在本机替博客回答，供它核对接口约定                      |

它原来是[博客仓库](https://github.com/Alicia24012867/Alicia24012867.github.io)里的 `auth/`，2026-12-24 带着历史独立出来，同一天用 Rust 重写。
