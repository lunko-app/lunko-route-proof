# LUNKO Route Proof

Two programs for Windows, and a third that they need:

- **`lunko-check`** answers a question about BNB Smart Chain. Did this payment arrive? Is this coin what it calls
  itself? Which wallet does this agent have? It asks two public operators through the Nym mixnet and says yes only
  when both of them say the same.
- **`route-proof`** checks that nothing went past the mixnet. It does not take the program's word for it: it watches
  from outside, at the doors of the Windows kernel, lays baits to show that it does see, and cuts the road in the
  middle of a question.
- **`lunko-nym`** is the road: the only one of them that talks to the network.

One command builds all three and proves the road on your own Windows:

```powershell
.\prove
```

```text
> lunko-check paid 0x0b06…63cf 0x19aa4e013a9ee07f20a10228c54761a0d673ca04 59.99 USDT

YES. 59.99 USDT arrived at 0x19aa4e013a9ee07f20a10228c54761a0d673ca04.
  block 140945382, final; fee 0.0000051615 BNB
  59.99 USDT from 0x52854a35cf896a57b3a861ba7fbd2171f2445ef2 to 0x19aa4e013a9ee07f20a10228c54761a0d673ca04
  Both operators say the same.
```

- **You see the text first.** The exact words that will leave the computer, everyone who gets them and what each of
  them sees. Nothing goes out before your yes.
- **It only reads.** It has neither a wallet nor a key nor a signature.
- **What you expect stays with you.** The operators learn which operation, address, coin or agent you ask about. They
  do not learn the amount and the wallet you compare it with: the comparison happens on your computer.
- **There is no other road.** When the mixnet does not answer, nothing is asked. The part that asks and reads runs in
  a container of Windows without any right to the network, so its only way out is the pipe to the Nym process.
- **You can keep a receipt** and read the verdict from it again later, offline.

## Build it

You need Windows 10 or 11 on x64, [Rust](https://rustup.rs) 1.94 or newer with the MSVC tools, and about 6 GB of free
disk space. No administrator rights are needed, for the build or for the programs.

```powershell
.\prove          # builds the three programs and runs the proof
.\prove build    # only builds them, into target\release
.\prove test     # runs the tests, all without the network
```

Everything but the road is made of 11 small libraries. The program that goes through the mixnet takes hundreds of
libraries of the Nym client, so give it time. If you build it by hand, do it as `prove.cmd` does, with the whole path
of `--target-dir` written with `/`: some libraries of Nym 4.0.0 cannot be built on Windows otherwise.

## Ask

```powershell
target/release/lunko-check paid <operation> <to> <amount> <coin>   # did this very payment arrive?
target/release/lunko-check look <operation>                        # what moved in it?
target/release/lunko-check coin <contract>                         # is this coin what it calls itself?
target/release/lunko-check agent <number> [<wallet>]               # does this agent take payments to this wallet?
target/release/lunko-check holds <address>                         # how much is there now?
target/release/lunko-check find                                    # fresh questions to try, ready to copy
```

The public node shows how an operation ended for about an hour, so take a fresh one from `find`. The others always
work. When this was written, these were their answers:

| Question | Answer |
|---|---|
| `coin 0x55d398326f99059ff775485246999027b3197955` | YES. This is USDT: its contract is the one on this program's list. |
| `coin 0x694747f292c81f43b5198c97033a61c839b25bcc` | NO. It calls itself USDT, and it is not: USDT is 0x55d398326f99059ff775485246999027b3197955. |
| `agent 5000 0xbf0e0e7afde9b7f42f5d93d3aebde53af14bba70` | YES. 0xbf0e0e7afde9b7f42f5d93d3aebde53af14bba70 is the wallet of agent 5000. |
| `agent 2 0x6446ad9821021eeb9f85b8a18b0153d58166d161` | NO. Agent 2 has no wallet at the moment: it was taken away, or the agent went to another owner and nobody has set a new one. |

| Answer | Code | When |
|---|---|---|
| YES | 0 | both operators show the same, and it is what you asked about |
| NO | 1 | both show the same, and it is something else: the payment failed, another amount, address or coin moved, the coin takes the name of another, the agent has another wallet |
| NOT YET | 3 | the payment is known, but its block is not final |
| CANNOT SAY | 4 | one operator is silent or both are, they differ, or what they show does not settle it |
| nothing was sent | 5 | you did not say yes |
| nothing was asked | 6 | the mixnet did not answer: there is no other road |

**A coin** is known by the address of its contract, never by the name it gives itself. The list has BNB, USDT and
USDC. A coin that takes the name of one of them, or a name that only looks the same, is called out.

**An agent** is a number in the public registry of [ERC-8004](https://eips.ethereum.org/EIPS/eip-8004), a standard
that is still a draft. The registry says which wallet takes the agent's payments. It does not say whether the agent is
honest, and `lunko-check` does not open the card the agent gives of itself.

`--receipt payment.json` keeps the receipt: the question, the exact text you saw, what each operator answered, the
entry gateway and the exit of the tunnel, and the times. `lunko-check reread payment.json` works the verdict out once
more from those answers alone. A receipt is not signed: it is your record, and it proves nothing to a stranger.

## Prove the road

```powershell
target/release/route-proof run
```

It takes four to seven minutes and no rights of an administrator. It asks real questions with the real programs, watches
every one of them from outside, and closes with one word:

| Word | Code | When |
|---|---|---|
| PROVEN | 0 | every check passed, the controls among them |
| NOT PROVEN | 1 | something went past the road, or happened that the rules do not name |
| NOT MEASURED | 3 | a control did not work on this system, so a zero would mean nothing and none is written |

To ask a question of your own, put it at the end: `route-proof run -- paid <operation> <to> <amount> <coin>`. It goes to
its operators through Nym and in no other way.

What makes a zero worth something:

- **The first observer** stands at the doors of the kernel. It starts each program the way a debugger does and stops it,
  from its first instruction to its end, at every call that can lead out: sockets, the name service, ping, files on other
  computers, the services of Windows.
- **The second** reads the tables of connections that Windows keeps, again and again. Whoever enters the kernel past the
  first still stands there. The report says how often it looked and how long the longest pause was.
- **The third** asks the memory of Windows whether anybody on this computer looked up the name of an operator.
- **Baits**: a program goes past the road in ten ways, before, during and after the real ones, 40 times in all. The first
  observer has to see each of them, the second every connection of theirs. One that is missed makes the whole proof "not
  measured".
- **A disguise**: the same program calls itself `lunko-nym.exe` and is caught all the same. The rules know a way out by
  where it leads.
- **A program that cheats** takes the place of `lunko-nym`. When the road is cut it asks the operators straight, and it
  has to be caught every time.
- **The road is cut** once before your yes and three times in the middle of a question, in three different ways, while a
  bait shows that the network itself is there.
- **Two nodes, two addresses**: the way into Nym and the way out of it have to be different nodes, and the other side has
  to see the address of that exit, by Nym's own directory, and not this computer's.

The folder it leaves holds `ROUTING-REPORT.md`, the same report as a page, the journal the observers wrote, the
receipts and what the programs said. This computer's own address is in none of them. What the proof does not show
stands in the report itself, under "What this does not prove".

```powershell
target/release/route-proof report <folder>     # the report once more from the journal: is it the same?
target/release/route-proof measure <folder>    # twenty rounds, through Nym and straight: how long does it take?
target/release/route-proof watch -- <program>  # every way out of a 64-bit program you name
```

[`windows.yml`](.github/workflows/windows.yml) builds everything on a Windows of GitHub, runs the tests and the proof, and
keeps the folder with the run.

### What the proof sends straight, on purpose

`lunko-check` and `lunko-nym` do none of this. The proof does, because a control that stays at home shows nothing:

| To whom | What | Why |
|---|---|---|
| `icanhazip.com`, an echo that Cloudflare runs | one request straight and one through Nym. It answers with the address it sees: this computer's, then the exit's | to show that the two differ and that the second is the exit's. This computer's own address is compared in memory and written down nowhere |
| the two operators | their names, empty connections, and one public question about agent 5000 from the program that cheats | to show that the observers would have seen the real programs do it |
| `example.net`, `1.1.1.1`, `9.9.9.9` and `192.0.2.77`, where nobody lives | the other baits | the same |
| Nym's directory | the public list of its nodes | to tell Nym's nodes from strangers |

`route-proof measure` asks the operators its public questions straight as well, to compare the times. Your own question
is never among them.

## Who is on the way

`lunko-check parties` prints this list, and so does every question before your yes.

| Who | Sees | Never sees |
|---|---|---|
| Nym directory, straight from this computer | the computer's address and that it uses Nym | recipients, names, content |
| Nym entry gateway, straight from this computer | the computer's address and how much it sends | recipients, names, content |
| Nym exit | the operator's address and name, how much is sent | the computer's address, the content |
| Cloudflare DNS, inside the mixnet | the operator's name, from the exit's address | the computer's address, the content |
| Quad9 DNS, inside the mixnet, when Cloudflare is silent | the same | the same |
| BNB Chain, PublicNode | the operation, address, coin or agent you ask about, from the exit's address | the computer's address, the amount and the wallet you expect |

## What it does not do

- It does not hide that this computer uses Nym: the directory and the entry gateway see that. A receipt and a proof
  name that gateway.
- It does not hide the question from the operators, and what it is about is public on the network.
- Two operators can be wrong together. They are run by different companies, and that is all that is claimed.
- BNB that a contract passes on inside an operation leaves no event. Then the answer is CANNOT SAY.
- Asking about a balance names your address to both operators.
- The container needs a profile, which Windows keeps in your account under the name `lunko-check`, or
  `lunko-route-proof` for the baits. The program makes it at the start and removes it at the end.

## What is where

| Folder | What | Takes |
|---|---|---|
| `crates/lunko-bnb-payment` | what to ask and what the answers mean; no network code | `serde_json` |
| `crates/lunko-nym` | the lines the two programs speak over their pipes | `serde`, `serde_json` |
| `crates/lunko-sealed` | the container of Windows and the job that ends everything together | nothing |
| `crates/lunko-check` | the program you ask: the yes, the question, the receipt | the three above, `serde_json` |
| `crates/route-proof` | the observers, the baits, the program that cheats, the report | the first three, `serde_json`; never `lunko-check` |
| `prove.cmd` | the one command | |
| `vendor/lunko-nym-process` | the program that goes through the mixnet, with no port and no direct way around it | the Nym client |
| `vendor/nym-sdk-4.0.0`, `vendor/nym-http-api-client-4.0.0` | two Nym crates with LUNKO's changes, listed in each `CHANGES-LUNKO.md` | |

The Nym client carries the libraries for paying for its own network, wallet code among them. These programs never call
it: the tunnel is the free one, and there is no key to sign with.

## Licence

Apache-2.0: see [LICENSE](LICENSE), [NOTICE](NOTICE) and [THIRD-PARTY.md](THIRD-PARTY.md). The name LUNKO is not part of
it: see [TRADEMARKS.md](TRADEMARKS.md). Found a hole? [SECURITY.md](SECURITY.md).
