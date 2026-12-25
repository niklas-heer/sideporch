+++
title = "How big a server"
description = "How many people a small server serves, how that was measured, and how to measure it yourself."
weight = 4
aliases = ["/docs/community/server-size/"]
+++

Short answer: a lot more than a small group needs. On a server with half a CPU and 512 MB of memory, Sideporch kept messages arriving within a second for **4,000 people online at once**, each of them posting every two minutes. Most teams are nowhere near that.

| Server | People online at once, still fast | Memory used then |
| --- | ---: | ---: |
| ½ CPU, 512 MB | 4,000 | 175 MB |
| 1 CPU, 1 GB | 7,200 | 305 MB |
| 2 CPUs, 2 GB | 11,200 | 372 MB |

**"Fast"** means 95% of messages are posted, and reach everyone looking at the channel, within one second. Nothing may fail, and nobody may fall behind. Each number held in every one of four or five runs, measured on the 0.7.1 candidate in November 2026.

## What to run

These numbers came from a fast machine, and real servers' CPUs are often slower. To leave room, plan with a quarter of them:

- **Up to 1,000 people online at once:** the smallest VPS you can find, a Raspberry Pi 4, or any home server. Half a CPU and 512 MB are plenty.
- **Up to 1,800:** 1 CPU and 1 GB.
- **Up to 2,800:** 2 CPUs and 2 GB.
- **More than that:** it will likely work on bigger machines, but it wasn't tested. Sideporch runs on one server with SQLite, which is not built for organisations of tens of thousands.

People online at once are usually a fraction of everyone with an account. Accounts themselves cost almost nothing: the tests had 12,800.

[Reading aloud and dictation](@/docs/community/server/speech-models.md) are the exception: while in use, their models take 0.6 to 3.5 GB of memory, and they run one at a time. Small servers are better off with Whisper tiny, or no speech models.

Signing in is deliberately slow work. Passwords are checked with Argon2, about 6 sign-ins a second on half a CPU. Sessions last 30 days, so this only matters if hundreds of people sign in at the same moment.

Disk grows with what people post and upload; text is small, and files take their own size.

## How it was measured

The load generator in [`tools/loadtest/`](https://github.com/niklas-heer/sideporch/tree/main/tools/loadtest) simulates people the way browsers use Sideporch:

- Each person keeps a live connection open.
- Each person looks at one of 10 channels, spread evenly.
- Each person posts a message there every two minutes on average (random intervals), and reloads the channel page every five minutes.
- It measures how long each post takes, how long until everyone else looking at that channel has the message, and how long pages take.

Posting every two minutes is far busier than most teams: 30 messages an hour, per person. With 10 channels, every channel has hundreds or thousands of people looking at it. Both make the test harsher than real use.

Each server size is a container with those CPU and memory limits, running the same image people install. It ran in [Colima](https://github.com/abiosoft/colima) (its default virtual machine: 4 CPUs, 6 GB) on an Apple M4 Mac on mains power, next to the load generator, and started from a database with 12,800 accounts. Each step ran for a minute after everyone had connected; server CPU and memory were sampled every two seconds. Each size ran four or five times, and a number of people only counts if every run passed it.

Near a size's limit, results vary from run to run. One step above each limit passed some runs and failed others: 4,400 people on half a CPU passed 2 of 4 runs, 8,000 on one CPU 4 of 5. The container runtime adds to that: in a check of 0.7.0 with 4,800 people on half a CPU, on the same Mac, two runs in [OrbStack](https://orbstack.dev/) were fast enough and three in Colima were not. The numbers here are the cautious side of that spread.

Version 0.8.0 was compared with 0.7.8 in December 2026, on a different machine (Linux, 16 cores, each server limited to half a CPU and 512 MB, without a container). Both stayed within the limit in every one of three runs with 4,000 and with 4,800 people. At 4,000 they were equally fast; at 4,800, close to the limit, 0.8.0 took longer: messages arrived within half a second and pages within 0.7 seconds, for 95% of them, against 0.3 and 0.2 seconds. It used about 30 MB more memory. The numbers above are still those of 0.7.1.

Until November 2026, this page gave 4,800, 9,600 and 12,800 or more, from one run per size around version 0.5.0. Repeated runs don't reach those. Part of the difference is the spread above; a small side-by-side check also found 0.7.0 slower than 0.5.0 near the limit, though with too few runs to be sure.

To run it yourself:

```sh
# Build the load generator for Linux, once:
docker run --rm -v "$PWD/tools/loadtest":/src -w /src rust:1-slim-bookworm \
  cargo build --release --target-dir /src/target-linux
# Then pick sizes (CPUs:memory) and numbers of people, and repeat the runs:
for run in 1 2 3; do
  RUN=$run tools/loadtest/run.sh "0.5:512m 1:1g" "1600 3200 4000 4800"
done
tools/loadtest/report.sh
```

## What limits it

For most of the range, the limit is CPU: fanning messages out to everyone who sees them. Memory stays small, at about 30 KB per connected person, and up to 45 KB near the limit, when messages wait to go out.

Version 0.3.0 did much worse:

| Server | 0.3.0 | 0.7.1 |
| --- | ---: | ---: |
| ½ CPU, 512 MB | 1,200 | 4,000 |
| 1 CPU, 1 GB | 1,600 | 7,200 |
| 2 CPUs, 2 GB | 2,400 | 11,200 |

These load tests found four problems, all fixed now:

- **Every browser got every message in full.** Sideporch 0.3.0 sent every new message, fully rendered, to every connected browser, whether or not it showed that channel. The work grew with the square of the people online. Browsers now say which channel they show; everyone else gets a short "something new" notice, once until they read it.
- **Rendering rebuilt everyone's usernames.** Every message and page rebuilt a list of all usernames and custom emoji. It is now kept until accounts or emoji change.
- **Mentions checked every account.** Finding who a message mentions scanned every account; it now looks up only the names in the message.
- **WebSocket buffers took most of the memory.** Each connection reserved 128 KB buffers, about 145 KB per person online. That filled half a gigabyte at 4,800 people. They are now sized for the small messages Sideporch sends.

## All results

Latencies are the 95th and 99th percentiles over the minute. "Seen" is from posting until the message reached everyone else looking at the channel. Server CPU is the average share of one core. The 0.3.0 runs started from 3,200 accounts, the 0.7.1 runs from 12,800.

The 0.7.1 tables combine four or five runs per size. Each row shows the slowest run at that number of people, the most memory any run used, and how many runs passed. A run stops at its first failure, and some runs started near the limit, so not every step ran every time. One run on 2 CPUs had a slow moment at 9,600 people (Seen p99 1.3 s) but stayed within the limit.

### 0.3.0: ½ CPU, 512 MB

| People online | Messages/s | Post p95 | Seen p95 | Seen p99 | Page p95 | Server CPU (avg) | Memory (max) | Result |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| 50 | 0.4 | 10 ms | 16 ms | 19 ms | 10 ms | 1 % | 13 MiB | ok |
| 100 | 0.7 | 10 ms | 23 ms | 25 ms | 9 ms | 2 % | 23 MiB | ok |
| 200 | 1.9 | 16 ms | 35 ms | 70 ms | 9 ms | 6 % | 40 MiB | ok |
| 400 | 3.4 | 87 ms | 113 ms | 184 ms | 72 ms | 15 % | 74 MiB | ok |
| 800 | 6.9 | 203 ms | 280 ms | 337 ms | 213 ms | 33 % | 137 MiB | ok |
| 1200 | 9.9 | 542 ms | 762 ms | 906 ms | 524 ms | 44 % | 213 MiB | ok |
| 1600 | 13.4 | 2.2 s | 2.9 s | 3.3 s | 2.3 s | 46 % | 289 MiB | too slow |

### 0.3.0: 1 CPU, 1 GB

| People online | Messages/s | Post p95 | Seen p95 | Seen p99 | Page p95 | Server CPU (avg) | Memory (max) | Result |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| 50 | 0.4 | 11 ms | 18 ms | 21 ms | 9 ms | 1 % | 13 MiB | ok |
| 100 | 0.8 | 13 ms | 25 ms | 30 ms | 12 ms | 2 % | 21 MiB | ok |
| 200 | 1.7 | 11 ms | 36 ms | 40 ms | 8 ms | 6 % | 42 MiB | ok |
| 400 | 3.6 | 40 ms | 58 ms | 70 ms | 32 ms | 17 % | 71 MiB | ok |
| 800 | 6.6 | 100 ms | 128 ms | 190 ms | 67 ms | 32 % | 139 MiB | ok |
| 1200 | 9.8 | 175 ms | 235 ms | 308 ms | 168 ms | 62 % | 200 MiB | ok |
| 1600 | 13 | 277 ms | 385 ms | 460 ms | 265 ms | 79 % | 262 MiB | ok |
| 2400 | 19.9 | 1.8 s | 2.5 s | 3 s | 1.7 s | 87 % | 400 MiB | too slow |

### 0.3.0: 2 CPUs, 2 GB

| People online | Messages/s | Post p95 | Seen p95 | Seen p99 | Page p95 | Server CPU (avg) | Memory (max) | Result |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| 50 | 0.5 | 12 ms | 15 ms | 17 ms | 8 ms | 1 % | 12 MiB | ok |
| 100 | 1 | 10 ms | 17 ms | 19 ms | 8 ms | 3 % | 21 MiB | ok |
| 200 | 1.6 | 11 ms | 24 ms | 27 ms | 10 ms | 6 % | 37 MiB | ok |
| 400 | 3.7 | 18 ms | 38 ms | 47 ms | 16 ms | 20 % | 69 MiB | ok |
| 800 | 6.4 | 46 ms | 63 ms | 81 ms | 31 ms | 44 % | 134 MiB | ok |
| 1200 | 10.3 | 62 ms | 84 ms | 123 ms | 65 ms | 80 % | 199 MiB | ok |
| 1600 | 13.1 | 106 ms | 147 ms | 194 ms | 108 ms | 106 % | 263 MiB | ok |
| 2400 | 21.1 | 259 ms | 350 ms | 418 ms | 256 ms | 162 % | 394 MiB | ok |
| 3200 | 25.6 | 1.3 s | 1.7 s | 2.3 s | 1.3 s | 163 % | 528 MiB | too slow |

### 0.7.1 candidate, 2026-11-28: ½ CPU, 512 MB

| People online | Messages/s | Post p95 | Seen p95 | Seen p99 | Page p95 | Server CPU (avg) | Memory (max) | Runs passed | Result |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| 1600 | 13 | 21 ms | 28 ms | 61 ms | 21 ms | 20 % | 55 MiB | 1 of 1 | ok |
| 2400 | 20 | 55 ms | 67 ms | 107 ms | 28 ms | 29 % | 100 MiB | 4 of 4 | ok |
| 3200 | 26.1 | 174 ms | 194 ms | 305 ms | 89 ms | 36 % | 147 MiB | 4 of 4 | ok |
| 4000 | 34.1 | 671 ms | 777 ms | 1 s | 367 ms | 42 % | 175 MiB | 5 of 5 | ok |
| 4400 | 37.7 | 998 ms | 1.2 s | 1.3 s | 583 ms | 42 % | 201 MiB | 2 of 4 | too slow |
| 4800 | 40.7 | 2.3 s | 2.6 s | 2.9 s | 1.1 s | 43 % | 183 MiB | 0 of 2 | too slow |

### 0.7.1 candidate, 2026-11-28: 1 CPU, 1 GB

| People online | Messages/s | Post p95 | Seen p95 | Seen p99 | Page p95 | Server CPU (avg) | Memory (max) | Runs passed | Result |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| 3200 | 26.7 | 28 ms | 36 ms | 50 ms | 21 ms | 39 % | 102 MiB | 1 of 1 | ok |
| 4800 | 41.7 | 86 ms | 106 ms | 207 ms | 52 ms | 66 % | 135 MiB | 3 of 3 | ok |
| 6400 | 54 | 222 ms | 266 ms | 374 ms | 127 ms | 80 % | 244 MiB | 4 of 4 | ok |
| 7200 | 61.6 | 371 ms | 439 ms | 545 ms | 201 ms | 84 % | 305 MiB | 4 of 4 | ok |
| 8000 | 67 | 1 s | 1.2 s | 1.3 s | 530 ms | 83 % | 382 MiB | 4 of 5 | too slow |

### 0.7.1 candidate, 2026-11-28: 2 CPUs, 2 GB

| People online | Messages/s | Post p95 | Seen p95 | Seen p99 | Page p95 | Server CPU (avg) | Memory (max) | Runs passed | Result |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| 6400 | 54.2 | 51 ms | 61 ms | 89 ms | 30 ms | 119 % | 181 MiB | 4 of 4 | ok |
| 9600 | 80.2 | 468 ms | 532 ms | 1.3 s | 241 ms | 160 % | 298 MiB | 4 of 4 | ok |
| 11200 | 93.6 | 381 ms | 440 ms | 491 ms | 207 ms | 162 % | 372 MiB | 4 of 4 | ok |
| 12800 | 107.1 | 3.1 s | 3.5 s | 3.9 s | 1.6 s | 166 % | 473 MiB | 0 of 5 | too slow |
