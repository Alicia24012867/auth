# 登录服务 auth.nymphilia.com

nymphilia.com 这个域名下所有需要登录的网页都在这里登录，博客只是其中一个应用。它是标准的 OpenID Connect 服务，协议部分交给通过 OpenID 官方认证的 [oidc-provider](https://github.com/panva/node-oidc-provider)；邀请、通行密钥和管理页是自己写的。Node 24 直接运行 TypeScript，数据存在 SQLite 里。

它原来是[博客仓库](https://github.com/Alicia24012867/Alicia24012867.github.io)里的 `auth/`，2026-12-24 带着历史独立出来。

## 怎么登录

- **邀请链接**：管理员在 `/admin` 为某人生成，有效期 1、7 或 30 天，只能用一次。打开后点一下按钮，这台设备就记住此人一年；浏览器支持时，页面会建议顺手加一个通行密钥。在微信里打开也能用。
- **通行密钥**：属于 `nymphilia.com`。管理员只用这种方式登录，管理页每 12 小时要求重新验证一次。
- 应用请求登录时，已经记住此人的设备直接回到应用，不再询问。

停用某人、删除某人或移除一台设备时，服务立刻向相关的应用发送 back-channel logout。此后，此人的刷新令牌和 `/me` 请求都会失败。

## 第一次使用

域名指向服务器、换上正式证书之后（见[博客仓库的 deploy/README.md](https://github.com/Alicia24012867/Alicia24012867.github.io/blob/main/deploy/README.md)）：

```sh
ssh nyc docker exec auth node src/cli.ts bootstrap --name <你的名字>
```

一小时内，在手机或电脑的浏览器里打开它打印的链接，创建通行密钥，随后进入 `/admin`。

其他命令：

```sh
ssh nyc docker exec auth node src/cli.ts setup-link               # 管理员的新通行密钥链接，比如换了手机
ssh nyc docker exec auth node src/cli.ts setup-link <名字或 id>   # 某个人的
ssh nyc docker exec auth node src/cli.ts people                   # 列出所有人
```

## 管理页 `/admin`

- **人**：名字、分组和邮箱（可选）；邀请链接；停用或恢复；删除；设备、通行密钥和最近的登录记录。给管理员的是通行密钥设置链接，不是邀请链接。
- **分组**：默认有 admin、friends、family，可以再加。应用按分组决定谁能看什么。
- **应用**：登记 OpenID Connect 应用。客户端密钥只显示一次；可以重新生成，旧的立刻失效。

## 应用怎么接入

博客后端就是这里的一个应用。登记后，应用需要知道这些：

- **配置信息**：`https://auth.nymphilia.com/.well-known/openid-configuration`，其中有各个端点的地址。
- **流程**：授权码流程，必须带 PKCE（S256）。保存密钥的应用用 HTTP Basic 发送客户端密钥（`client_secret_basic`）；不保存密钥的应用只靠 PKCE。
- **身份信息**：scope 用 `openid profile groups`。ID 令牌和 `/me` 都带 `sub`（不会变的 id）、`name` 和 `groups`。管理员填了邮箱时，`email` scope 给出 `email`（`email_verified` 为 false）。
- **令牌**：访问令牌和 ID 令牌 10 分钟，刷新令牌最长 30 天，都用 RS256 签名，公钥在 `/jwks`。允许刷新令牌的应用每次登录都会得到一个；每次刷新，应用都会得知停用和分组的变化。
- **登出**：把用户送到 `/session/end`。登出页上可以选择只登出这个应用（设备仍记得此人），或者让这台设备也忘掉此人。
- **back-channel logout**：服务把 `logout_token`（一个 JWT，带 `sub` 和 `sid`）POST 到应用登记的地址，应用验证签名后结束对应的会话。这个地址必须是公网地址：为防止 SSRF，服务不向 localhost 和内网地址发请求。
- **本地开发**：登记为本机应用（native）时，跳转地址可以用 `http://localhost/…` 或 `http://127.0.0.1/…`，端口任意。

## 本地开发

```sh
npm ci
npm run dev      # http://localhost:3000，数据在 data/，不进仓库
npm run check    # 格式、类型和全部测试；通行密钥测试需要 Chrome
npm run format   # 按 .prettierrc.json 排版代码
```

本地第一次使用时运行 `node src/cli.ts bootstrap --name <名字>`。

### 页面的样子

云海上立着一扇门，跟随系统的浅色或深色，是白天或夜里。没登录时门关着；通行密钥验证成功后门先打开，约 1.7 秒后再去应用；登出时门关上。门后的几座小岛上各有一扇小门，就是这个域名下的各个应用。所以页面上的话也只说整个域名，不提哪一个应用，除非正是它请人登录。

- 门的状态写在 `data-door` 里：`shut`、`opens`、`open`、`closes`，由每一页的 `door` 决定（`src/html.ts`），动画在 `public/style.css`。系统开启减少动态效果时全部静止，也不等门打开。
- 画在 `art/`，提示词见 [art/README.md](art/README.md)。换画后运行 `python3 scripts/door.py`，它裁出门板和门洞里的风景，写进 `public/`。
- 字体在 `public/fonts/`，只有拉丁字母；其他文字（比如中文名字）用系统字体。
- 图片和字体的地址带着内容的哈希（`src/static.ts`），浏览器长期保存，内容变了地址也变。新增文件时在那里登记。
- 左上角的名字取自 `AUTH_RP_NAME` 第一个点之前的部分。管理页没有门，只在标题后面有一段天空。

页面写在 `html` 模板字符串里，由手工排版：`.prettierrc.json` 让 Prettier 不改动模板的内容，否则页面里的空白会变。

| 环境变量       | 默认值                   | 作用                                                    |
| -------------- | ------------------------ | ------------------------------------------------------- |
| `AUTH_ISSUER`  | `http://localhost:3000`  | 服务自己的地址；服务器上是 `https://auth.nymphilia.com` |
| `AUTH_RP_ID`   | issuer 的域名            | 通行密钥所属的域名；服务器上是 `nymphilia.com`          |
| `AUTH_HOME`    | `https://nymphilia.com/` | 登录页“返回网站”的去处，也是直接在这里登录后的去处      |
| `AUTH_RP_NAME` | `nymphilia.com`          | 密码管理器里通行密钥旁和各页上显示的名字                |
| `AUTH_DATA`    | `data`                   | 数据库和密钥所在的文件夹                                |
| `PORT`         | `3000`                   | 端口                                                    |

用 `http://` 地址时，Cookie 不带 Secure 标记和 `__Host-` 前缀，只适合本地开发。

## 数据

服务器上的 `/srv/auth/data` 里有两样东西，都只在服务器上，不进仓库：

- `auth.db`：SQLite 数据库（WAL 模式），存人、分组、设备、通行密钥、链接、应用和记录。记录保留一年，过期的链接 30 天后删除。
- `keys.json`：签名密钥，第一次启动时生成。

DigitalOcean 的 Backups 会把它们一起备份。丢了 `keys.json`，应用手里的令牌全部失效，大家需要重新登录；丢了 `auth.db`，需要重新邀请所有人。

## 发布

推送 `main` 时，`.github/workflows/deploy.yml` 依次做这些事。拉取请求只做第 1 步；只改了 Markdown 文件或 `art/` 的推送不运行。

1. 运行 `npm run check`，构建镜像 `nymphilia/auth:<提交号>`，再按服务器的方式试运行一次：只读、没有特权、没有网络、空的数据文件夹。
2. 镜像经 `docker save | gzip` 打包，用部署密钥交给服务器。服务器确认包里只有这一个镜像，载入并启动它，最多等 90 秒，直到健康检查通过。
3. 不健康就自动退回上一版，工作流的这一步失败。出错信息只说容器的状态，因为 Actions 的日志是公开的；要看原因，在服务器上运行 `docker logs auth`。

部署密钥的私钥只存在这个仓库的 Actions secret `VPS_DEPLOY_KEY` 里，没有这个 secret 时不发布。服务器的 `~/.ssh/authorized_keys` 用 `restrict,command="/srv/site/bin/deploy auth"` 限制它：只能交付登录服务的镜像，不能登录，也不能发布别的东西。

### 回滚

```sh
ssh nyc /srv/site/bin/activate auth                    # 列出保留的镜像，* 是当前在线的
ssh nyc /srv/site/bin/activate auth <40 位提交号>      # 切回这一个；不健康时自动退回
```

服务器保留最新的 3 个镜像，外加在线的那个。

### 服务器上的文件

| 仓库里               | 服务器上                     | 作用                                                                      |
| -------------------- | ---------------------------- | ------------------------------------------------------------------------- |
| `deploy/compose.yml` | `/srv/auth/compose.yml`      | 容器                                                                      |
| `deploy/auth.caddy`  | `/srv/proxy/conf/auth.caddy` | 所有请求转给容器的 3000 端口，带 HSTS 和压缩；`http://` 跳转到 `https://` |

页面的安全头（CSP、禁止被嵌入等）由服务自己设置。这两个文件改动后不会自动同步，需要手动复制到服务器再生效：

```sh
scp deploy/compose.yml nyc:/srv/auth/ && ssh nyc docker compose -f /srv/auth/compose.yml up -d
scp deploy/auth.caddy nyc:/srv/proxy/conf/ && ssh nyc docker exec caddy caddy reload --config /etc/caddy/Caddyfile
```

接收镜像、切换版本的脚本（服务器上 `/srv/site/bin/` 里的 `deploy`、`image` 和 `activate`）和博客后端共用，放在博客仓库的 [deploy/](https://github.com/Alicia24012867/Alicia24012867.github.io/tree/main/deploy)。

## 代码

| 位置                                                                 | 内容                                                           |
| -------------------------------------------------------------------- | -------------------------------------------------------------- |
| `src/main.ts`、`src/config.ts`                                       | 启动和退出、每小时清理过期数据；从环境变量读取配置             |
| `src/provider.ts`                                                    | oidc-provider 的设置：令牌时长、身份信息、登出页               |
| `src/app.ts`、`src/routes.ts`、`src/http.ts`                         | 请求处理、页面路由、安全头和跨站请求检查                       |
| `src/pages.ts`、`src/html.ts`、`src/static.ts`、`public/`            | 页面、样式、图片和字体                                         |
| `art/`、`scripts/door.py`                                            | 门的原画和提示词；把门板和门后的风景裁出来                     |
| `src/admin.ts`                                                       | 管理页                                                         |
| `src/people.ts`、`src/devices.ts`、`src/passkeys.ts`、`src/links.ts` | 人和分组、设备、通行密钥、邀请和设置链接                       |
| `src/sessions.ts`、`src/apps.ts`                                     | 结束会话并通知应用；登记的应用                                 |
| `src/db.ts`、`src/adapter.ts`、`src/keys.ts`                         | 数据库、oidc-provider 的存储、签名密钥                         |
| `src/cli.ts`                                                         | 服务器上用的命令                                               |
| `scripts/contract-issuer.ts`                                         | 博客后端的接口测试用的登录服务，由博客仓库启动                 |
| `test/`                                                              | OIDC 全流程、页面和管理页的测试；通行密钥用 headless Chrome 测 |
