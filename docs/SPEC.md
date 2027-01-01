# JambatanPrinter: engineering specification

Status: v2, 27 December 2026. Version 1 was written **before** any product code. This version describes the product as built; §0.4 lists what is done, planned and untested.
Research method: primary documentation was fetched and read, and the riskiest assumptions were tested with throwaway probes.

**How to read the claims**

| Tag | Meaning |
|---|---|
| **[V]** | Verified: read in the cited primary source, or measured by a probe described in §0.3 |
| **[S]** | Secondary source only |
| **[A]** | Assumption: reasonable, not proven |
| **[R]** | Recommendation / design decision |
| **[U]** | Unknown: must be tested, listed again in §20.3 |

---

## 0. Summary

### 0.1 The product in one paragraph

One computer (the **host**) has the printer. Phones and other computers (the **clients**) pair with it once by scanning a QR code. From then on the printer stays available, **no matter what happens to the network**: new router, new IP address, Wi-Fi to cable, home to mobile data. Every setting the printer has on the host is available on the client, with the host's own defaults.

### 0.2 Two requirements that drive the design

1. **Always shared.** Mobility Print's sharing breaks when the network changes. The cause is documented by PaperCut itself: its troubleshooting guide says the server must have a *static IP address*, known-host mode installs the server's IP/hostname into each client, and its internet path (Cloud Print) "does not support Android or iOS devices" **[V: S1, S2, S5]**.
   → *We never store an IP address as the identity of a host.* A host is identified by its **public key**. Addresses are hints that are rediscovered continuously.
2. **Same settings as the server.** Mobility Print uses generic drivers with "basic finishing options" and points users elsewhere for trays, stapling and so on **[V: S4]**.
   → *The host's driver is the single source of truth.* The host reads the full feature list out of the real driver, including vendor-specific features, custom paper ranges and colour options, and the client displays that list. A job starts from the host's saved driver settings and changes only what the user explicitly changed.

### 0.3 Probes run during research

| # | Question | Result |
|---|---|---|
| P1 | Can two iroh endpoints find each other on a LAN with **no internet and no relay**, by key only, and recover when addresses change? (Linux network namespaces, bridge, mDNS) | **Yes.** Host IP changed: working again 3.5 s later. Both moved to a different subnet ("router swapped"): 3.4 s. Link down 5 s: 1.4 s after link-up. About 3 s of the first two is our own dead-connection timeout; the reconnect itself took 0.3–0.4 s **[V: prototype; see §16 for the product]** |
| P2 | Does the networking stack cross-compile for Android arm64 (NDK 28.2, API 26)? | **Yes** **[V]** |
| P3 | Does a Rust GUI + PDF renderer cross-compile to one Windows `.exe`? | **Yes**, 6.6 MB **[V]** |
| P4 | Does the Microsoft IPP Class Driver accept our software IPP server on `127.0.0.1`? | **Yes.** Tested on Windows Server 2025 after version 1 of this document: `Add-Printer -IppURL` creates the queue with the driver that Windows already has, and jobs from programs arrive as PDF or PWG raster **[V: `tests/windows/agent.ps1`]** |

### 0.4 State of the implementation

| Part | State |
|---|---|
| Host: sharing, settings from the driver, queue, hold and PIN, quota, cost, history, CSV | built |
| Client: outbox, resume, reconnect, live settings, own sizes | built |
| Windows: window, tray, service, installer, driverless queue | built, tested on Windows Server 2022 and 2025 in CI |
| Android: pairing, shared files, Android's print screen, background delivery | built, tested on an Android 15 emulator in CI |
| Network changes, own relay, public relay | built, tested in CI with Linux network namespaces |
| Linux: same program, CUPS host and queue | built, tested in CI |
| Original-driver mode (§4.6) | engine built, hidden in the window because it needs a driver on the client |
| Server or client, chosen before anything else (§15) | built, tested in CI |
| Updates from GitHub releases (§18) | built, tested in CI on Windows and Android with a release made for the test |
| macOS, iOS, code signing | not built |

**Driver survey.** The capability model was run against 12,385 printer descriptions (PPD files of the Linux driver collections): none lost a choice; 8,322 offer custom paper and 5,099 take typed values. Windows vendor drivers were **not** surveyed; they need the printers' own installers. The Windows side was tested with nine drivers that ship with Windows.

**Two internets.** Printing between networks that cannot reach each other, and hosts that move between them, were tested with the shared core in Linux network namespaces, through an own relay and through iroh's public relays. The emulator test changes from Wi-Fi to mobile data, but both reach the computer through the same machine.

**First real use (27 December 2026, version 0.1.0, a PC with an Epson L3250):** no printer listed and "No network". Three faults in the design can cause it: the list waited for every driver, and the network waited for WMI without a time limit and needed the multicast port. With WMI frozen, 0.1.0 stayed off the network without an error **[V: CI]**, but still listed its printers; a missing list was only reproduced with a virtual driver that hangs. All three are gone in 0.1.1 and covered by tests that break them on purpose (`apps/desktop/tests/broken_drivers.rs`, `crates/node/tests/no_multicast.rs`, WMI frozen in `tests/windows/app.ps1`). Which of them hit that PC is not known. With 0.1.1 the owner reports that it works there.

**Not tested yet:** real printers of any brand, Windows vendor drivers, a real phone (the emulator runs the x86-64 library; the ARM ones have only been built), Windows 10 and 11 desktop editions, networks of two real providers, Wi-Fi that filters multicast.

---

## 1. PaperCut Mobility Print architecture analysis

What it is **[V: S3]**: a server installed on the print server "in front of the existing print services", which publishes queues to clients and "uses the existing native print queuing system and drivers".

| Aspect | Documented behaviour | Source |
|---|---|---|
| Job transport | Mostly **PDF over IPP**; HTTP API for Chrome and Android | S3a |
| Windows/macOS clients | PostScript from PaperCut's Global Print Driver, then converted to PDF on the server with GhostTrap unless the destination uses the same driver | S3a |
| Server side | Converts PDF to the printer's language "using the drivers installed on the server" | S3a |
| Discovery | mDNS (one subnet), DNS-SD (needs DNS admin), known host (address baked into the client) | S3b |
| Ports | 9163 / 9164 | S1b |
| Internet printing | Cloud Print: WebRTC with STUN/TURN; **ChromeOS, Windows, macOS only** | S2, S5 |
| Client address cache | Chrome extension caches a printer for 3600 s | S1b |
| Standalone security | "No user authentication or secure printing when Mobility Print is not connected to PaperCut NG/MF" | S4 |
| Scale on desktop Windows | Windows 11 as server: 20 simultaneous connections | S2 |
| Known-host limits | IPv4 only; one server at a time for most clients | S1b, S3b |
| Paper | Label printers and plotters excluded because of non-standard page sizes | S2 |

**Why sharing stops when the network changes** (analysis): identity equals address. mDNS records and known-host installs hand the client an IP or hostname; when that changes, installed queues point at nothing. The vendor's advice is a static IP and "the same network".

We take the *architecture idea* that is common to CUPS, AirPrint and every IPP server (standard job format in, native driver out). We copy no code, branding, assets or wire details.

## 2. PaperCut NG / MF comparison

| | Mobility Print (free) | NG (paid; free up to 5 users **[S]**) | MF (paid, via partners) | Print Deploy (bundled with NG/MF) |
|---|---|---|---|---|
| Purpose | Get BYOD devices printing | Track and control printing | NG plus copy/scan/fax control on the device panel | Push queues and drivers to managed PCs |
| Print sharing | yes | through Mobility Print | through Mobility Print | yes |
| User authentication | no (standalone) | yes | yes | yes |
| Quotas, reports (75+), policies, cost, client billing | no | yes | yes | no |
| Secure release | no | yes (release station) | yes, on the MFD | no |
| Embedded MFD software | no | no | **yes, needs supported hardware** | no |
| Cloud Print on Android | **no** | no | no | no |

Sources: S4, S6, S7, S8. Others considered: Windows sharing (SMB, §4), CUPS (§6), Microsoft Universal Print (needs a Microsoft 365/Entra subscription, so excluded by the no-subscription rule).

## 3. Feature inventory

Columns: **MP** = in Mobility Print standalone; **NG/MF** = needs the paid product; **Ours** = where our implementation comes from (`OS` spooler, `Drv` printer driver capability, `Own` our code); **Phase** = roadmap phase (§19). "Backend" is never a hosted service: it is always the host PC. Everything below is practical in Rust.

### 3.1 Printers

| Feature | MP | NG/MF | Ours | HW needed | Phase |
|---|---|---|---|---|---|
| Detect USB / network printers | yes | | OS | | 3 |
| Name, model, port, connection type | part | | OS | | 3 |
| Share / unshare, rename for clients | yes | | Own | | 4 |
| Printer online/offline/paper/jam status | part | | OS (as good as the driver reports) | | 3 |
| Per-device printer permission | no | yes | Own | | 11 |
| Re-appear after unplug / reboot | yes | | OS + Own polling | | 4 |
| **All driver settings on the client** | no (generic) | partly, via vendor driver | Drv + Own | | 3, 9 |
| **Custom paper size** | no | driver | Drv + OS forms + Own | printer must accept it | 3, 9 |
| **Colour settings as on the server** | no (basic) | driver | Drv + Own | | 3, 9 |
| Presets saved from the vendor's own dialog | no | partly | OS (`DEVMODE`) + Own | | 9 |

### 3.2 Clients and connection

| Feature | MP | Ours | Phase |
|---|---|---|---|
| Discover hosts on the LAN | yes (mDNS) | Own (mDNS, by key) | 5 |
| Survive IP / router / SSID change | **no** | Own | 5 |
| Print over the internet from Android | **no** | Own (peer-to-peer, relay fallback) | 5, 10 |
| Multiple hosts at once | limited | Own | 6 |
| Remember printers, reconnect automatically | part | Own | 6 |
| Job kept and sent later when the host is away | no | Own (durable outbox) | 9 |
| Print from any app | yes | OS print dialog on Android and Windows | 8 |
| Authorise / revoke devices | no | Own | 10 |

### 3.3 Jobs and administration

| Feature | MP | NG/MF | Ours | HW | Phase |
|---|---|---|---|---|---|
| Queue, status, cancel, retry | OS queue | | Own + OS | | 9 |
| Owner, document, pages, timestamps | part | yes | Own | | 9 |
| Resume interrupted transfer | no | no | Own | | 9 |
| No duplicate prints | no claim | no claim | Own (job UUID) | | 9 |
| History, statistics, CSV reports | no | yes | Own | | 11 |
| Quota, page limit, cost per page | no | yes | Own | | 11 |
| Force B&W / duplex | no | yes | Own + Drv | duplex unit | 11 |
| Hold and release with PIN | no | yes | Own (release from the phone or host screen) | | 11 |
| Release at the printer panel, badge readers | no | MF | **not possible without vendor SDK/hardware** | yes | none |
| Groups, roles, multi-host console | no | yes | Own, later | | 11+ |
| Audit log | no | yes | Own | | 11 |

### 3.4 Formats

| Format | On the host | Notes |
|---|---|---|
| PDF | Rendered by us, printed through the driver | Main format. Universal |
| JPEG, PNG | Same path | |
| PWG Raster | Decoded and printed through the driver | Fallback for the Windows and CUPS clients |
| PCL, PostScript, vendor RAW | Passed to the spooler unchanged (`RAW`) | **Only** correct if it was produced by a driver matching the printer; used by the "original driver" client mode (§4.6) |
| EMF | Never on the wire | Internal to the Windows spooler, tied to the driver |
| DOCX and similar | Not accepted | The app prints it; the OS gives us PDF or raster |

## 4. Windows printer infrastructure

### 4.1 Facts that shape the design

* The class driver era is arriving: no new third-party drivers through Windows Update from January 2026, IPP class driver ranked first from July 2026, only security fixes from July 2027. Vendor installers keep working and Microsoft has "no plans to disable print features" of the legacy platform **[V: M1]** (M1 states 15 January 2026; the July 2026 and July 2027 dates are from secondary coverage **[S]**).
* Windows protected print mode removes third-party drivers and blocks loading port monitors and print providers **[V: M2]**. → A custom port monitor is a dead end.
* `Add-Printer -IppURL <url>` is a documented parameter for directed discovery of an IPP printer **[V: M3]**, and users report it works with protected print mode on **[V: M4]**.
* GDI printing from a Windows service is explicitly supported; GDI+, `System.Drawing` and `System.Printing` are not **[V: M5]**. The service sees the printers known to its account.
* A printer page above roughly 350 MB in a spool file can fail silently **[V: M6]**.

### 4.2 API map

| Need | API | Admin? |
|---|---|---|
| List printers | `EnumPrintersW` level 2, `PRINTER_ENUM_LOCAL \| CONNECTIONS` | no |
| Status | `GetPrinterW` | no |
| Standard capabilities | `DeviceCapabilitiesW` (`DC_PAPERS`, `DC_PAPERNAMES`, `DC_PAPERSIZE`, `DC_MINEXTENT`, `DC_MAXEXTENT`, `DC_BINS`, `DC_BINNAMES`, `DC_DUPLEX`, `DC_COLORDEVICE`, `DC_ENUMRESOLUTIONS`, `DC_MEDIATYPES`, `DC_COLLATE`, `DC_COPIES`) | no |
| **Every** driver feature | `PTOpenProvider`, `PTGetPrintCapabilities` (XML) | no |
| Apply features | `PTMergeAndValidatePrintTicket`, `PTConvertPrintTicketToDevMode` | no |
| Host defaults and presets | `DocumentPropertiesW` (public **and private** driver data) | no |
| Custom paper form | `AddFormW`, `EnumFormsW` | printer administer right; the service has it |
| Print | `CreateDCW`, `StartDocW`, `StartPage`, `StretchDIBits`, `EndPage`, `EndDoc` | no |
| RAW print | `OpenPrinterW`, `StartDocPrinterW`, `WritePrinter`, `EndDocPrinter` | no |
| Job state, cancel | `GetJobW`, `SetJobW(JOB_CONTROL_DELETE)` | own jobs no, others yes |
| Add a queue on a client | `Add-Printer -IppURL`, `Add-PrinterPort` | normally yes; we elevate only for this step |

A printer queue is **not** created by opening a TCP socket. It is created through the spooler with a driver and a port; our software only provides the endpoint that the port talks to.

### 4.3 Options compared

| Option | Verdict |
|---|---|
| A. SMB sharing | Rejected as the base. Needs Windows accounts and matching drivers on the client, is LAN-only, name/IP-bound, has no Android support and a long security history (Point and Print) |
| B. Our own IPP server | **Chosen for Windows/Linux/macOS clients**, but on the *client's loopback*, not on the host (§4.5) |
| C. Virtual printer + port monitor | Rejected. Third-party DLL inside the spooler; blocked by protected print mode |
| D. RAW forwarding | **Chosen as an optional mode** (§4.6) for users who want the vendor's exact driver dialog |
| E. PDF-based job format | **Chosen** as the main document format |

### 4.4 Recommended pipeline

```mermaid
flowchart LR
  subgraph Phone [Android phone]
    A1[Any app: Print] --> A2[Jambatan PrintService] --> A3[(Outbox)]
  end
  subgraph PCB [Client PC]
    B1[Any app: Ctrl+P] --> B2[Windows queue] --> B3[Agent on 127.0.0.1] --> B4[(Outbox)]
  end
  A3 -- "QUIC, addressed by key" --> H1
  B4 -- "QUIC, addressed by key" --> H1
  subgraph PCA [Host PC]
    H1[Job store] --> H2[Render + driver settings] --> H3[Vendor driver] --> H4[Printer]
  end
```

### 4.5 Why the client's queue points at itself

If a Windows queue pointed at the host's address we would recreate Mobility Print's bug. The queue therefore points at an agent on `127.0.0.1`, which never changes. The agent stores the job, then delivers it over the key-addressed tunnel whenever the host can be reached. Windows sees an always-available printer. **[R]**

### 4.6 Two client modes on Windows

| | Driverless (default) | Original driver |
|---|---|---|
| Queue driver | Microsoft IPP Class Driver | The vendor's driver, installed on the client by the user |
| Port | `http://127.0.0.1:47632/ipp/print/<id>` | Standard TCP/IP port to `127.0.0.1` |
| Data | PDF or PWG raster | Driver's own RAW output, forwarded untouched |
| Settings in the app's print dialog | Standard ones; vendor features are set in the Jambatan window | **Identical dialog to the host, everything** |
| Limits | The class driver shows named papers only and ignores ranges, so own sizes are entered in Jambatan and offered by name **[V: CI]** | Not possible with protected print mode; drivers that insist on two-way USB communication may refuse a network port **[A]** |

## 5. Windows API and Rust feasibility

Everything in §4.2 is a flat Win32 function in the `windows` crate (Microsoft, 0.101, November 2026) **[V: crates.io]**. No C++ is needed. Calling Win32 is unavoidable: no library can print on Windows without it.

Non-Rust pieces, kept as small as possible:

| Piece | Why |
|---|---|
| Kotlin shell of the Android app | `PrintService`, activities and permissions exist only as Java/Kotlin framework classes |
| One PowerShell call on Windows clients | `Add-Printer -IppURL` has no documented Win32 equivalent **[V: M4, unanswered there]** |
| NSIS script | Installer |

**Service versus user app** **[R]**: the same engine runs either (a) as a Windows service under LocalSystem, started before login, or (b) inside the window app under the user's account. The service sees machine-wide printers; per-user connections such as `\\server\printer` are visible only in mode (b). The installer offers (a) as the default because of "always shared".

**Sleep.** A sleeping PC shares nothing. The host has a "keep this PC awake while sharing" switch using `SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED)`. It cannot stop a user from choosing Sleep or closing a laptop lid.

## 6. IPP / IPPS architecture

* IPP is used **between the operating system and our agent on the same machine**, because that is the interface operating systems understand. It is not used across the network, where it would tie us to addresses and certificates.
* The agent implements IPP/2.0 with `Print-Job`, `Create-Job`, `Send-Document`, `Validate-Job`, `Cancel-Job`, `Get-Job-Attributes`, `Get-Jobs`, `Get-Printer-Attributes`, `Identify-Printer`, and the attributes in table 5 of PWG 5100.14 (IPP Everywhere 1.1) **[V: P1]**. A job is known from `Create-Job` until it is in the outbox: Windows asks about it in between, and cancelled the job when the answer was "not found" **[V: CI, Windows Server 2022]**.
* The class driver of Windows ignores custom size ranges **[V: CI on Windows Server 2025]**. A user therefore adds own sizes per printer ("80 × 200"), which the agent offers as named papers.
* Capability mapping: `media-supported` including `custom_min_…`/`custom_max_…`, `media-col-database` with a size range, `media-source`, `media-type`, `sides`, `print-color-mode`, `print-quality`, `printer-resolution`, `finishings`, `output-bin`.
* IPPS is not used on loopback: traffic never leaves the machine. The agent binds only `127.0.0.1` and rejects requests whose `Host` header is not loopback (protects against DNS rebinding from a browser).
* We do not claim "IPP Everywhere" or "Mopria" certification; those are certification programmes.

## 7. Host–client networking

### 7.1 Transport decision

**iroh 1.x** (MIT/Apache-2.0, 1.7.0 released 10 December 2026, 1.0 in June 2026): QUIC where peers are dialled by Ed25519 public key, with NAT traversal and end-to-end-encrypted relay fallback **[V: crates.io, I1, I2]**.

| Alternative | Why not |
|---|---|
| rustls/axum + own mDNS | Works on a LAN; internet, NAT traversal and roaming would have to be built by us |
| quinn directly | Same |
| libp2p | Larger; built for swarms |
| WireGuard/Tailscale | Extra install or account, a VPN profile on the phone |
| WebRTC | Heavy, needs signalling server |

### 7.2 Paths, in order of preference

1. Same LAN, found by multicast. **No internet required** (P1).
2. Last known addresses, tried in parallel.
3. Direct internet path by hole punching (iroh documents about 9 in 10 network conditions **[V: I2]**).
4. Relay. Sees only encrypted packets **[V: I1]**.

No inbound port forwarding is ever required.

### 7.3 Honest statement about relays

Printing between two *different* networks needs some reachable meeting point. Choices:

| Setting | Cost | Trade-off |
|---|---|---|
| **Public** relays run by n0 (default) | free | n0 states they are for development and testing, shared, with no uptime guarantee **[V: I1]**. Host ID and addresses are published to n0's lookup service |
| **Own** `iroh-relay` | a small VPS or a home server with a public address | Full ownership. Open-source binary with token or allow-list access **[V: I3]** |
| **Off** | free | LAN only |

LAN printing never depends on this setting.

Public relays limit the speed of each connection; n0 does not publish the limit ([rate limiting](https://docs.iroh.computer/relays/rate-limiting)). Measured once from a GitHub runner with UDP blocked, so that nothing could go directly: a one-page document of under 1 kB came out after 0.1 s, 1 MB after 22 s, 5 MB after 144 s, and after 114 s another time (`tests/net/run.sh public`). A direct connection does not have this limit.

**Lines that lose packets.** iroh's usual congestion control, CUBIC, takes every lost packet for a full line and slows down; weak Wi-Fi and mobile data lose packets although there is room. Version 0.1.3 therefore uses BBR3, which measures the line instead. The library marks its BBR3 as experimental, which is why `tests/net/run.sh` moves devices, changes the speed and loses packets in the middle of long documents. Seconds until the host had the document, on a simulated line (`tests/net/wire.py`), three runs each, slowest and fastest:

| Line | Document | 0.1.2 | 0.1.3 |
|---|---|---|---|
| 100 Mbit/s, 5 ms one way, no loss | 18 MB | 1.7–1.8 | 1.8 |
| 100 Mbit/s, 5 ms, 1% lost | 8 MB | 4.9–5.3 | 0.8–0.9 |
| 20 Mbit/s, 20 ms, no loss | 4 MB | 2.0 | 2.0 |
| 20 Mbit/s, 40 ms, 0.5% lost | 4 MB | 6.4–7.9 | 2.2 |
| 10 Mbit/s, 60 ms, 1% lost | 4 MB | 23–34 | 4.2–4.5 |

One case became slower: when the host gets another address on the same network in the middle of a document, going on takes up to 4 s longer than before (8 MB at 20 Mbit/s: 3.9–7.8 s instead of 3.8). Nothing is lost.

The sender decides, so it is the using device that needs the new version. BBR3 does not help on a public relay: through a relay limited to 60 kB/s both took the same time. The apps say when a connection goes through a relay.

### 7.4 Scenarios

| | Result |
|---|---|
| A. Same Wi-Fi | Multicast, direct |
| B. A device on cable and Wi-Fi at once, whether that is one network or two | Multicast on every interface since 0.1.5, also on one that comes later. Up to 0.1.4 only the interface of the default route was used, and a server on the other network did not appear |
| C. Different subnets | Multicast does not cross routers, so the server does not appear by itself. A pairing link connects once and for all; then last-known address, or hole punch/relay |
| D. Different internet connections | Hole punch, else relay. Impossible with relays Off |
| E. Host restarts / disconnects / new IP | Same key; found again automatically. Jobs wait in the outbox |
| F. Same printer name on two hosts | Printers are identified by (host key, printer ID); shown as "Name @ Host" |

### 7.5 Reconnect rules

* The client holds one connection with a 3 s keep-alive, a 10 s idle timeout, and per path a 2 s keep-alive and 6 s timeout, so that a dead path is noticed quickly. A separate watcher asks the host every 3 s whether it still answers and waits up to 8 s, or 2 s once the host has announced another address.
* A printer added to Windows is set to print after spooling. By default Windows starts to send a job while the program still prints it, and Windows Server 2025 now and then does so before the spool file is there: it deletes the job (event 372, error 2) and nobody is asked. Measured in rows of quick jobs: 2 of 1400 lost with the default, none of 1400 with the setting. The error was the same in both cases where it was logged, and no connection reached Jambatan. The price is that a long document starts a little later.
* A job that comes in the moment another one ends starts at once. The host used to find the printer busy then, and the job waited for the next look at the printers, up to five minutes.
* A host that has just started answers questions about printers only after it has read them once. A job for a printer that it does not see (unplugged, spooler still starting) stays in the client's outbox and is tried again; it fails only if the printer is there and not shared. So a job for a printer that was removed for good waits until the user cancels it.
* Reconnect immediately on: OS network-change event, multicast sighting of a paired host, user action, new job. Otherwise back off 1, 2, 4 … 30 s, forever.
* Android does not let native code watch interfaces reliably; Kotlin's `NetworkCallback` calls iroh's `network_change()`.
* The host never "gives up" either: the engine watches its own endpoint and rebuilds it if it dies.

## 8. Discovery

| Mechanism | Use |
|---|---|
| mDNS-style multicast via `iroh-mdns-address-lookup` | **Primary.** Announces key and addresses. The name is asked for afterwards, over the encrypted connection |
| QR code / pairing link | First contact; works across networks |
| Last-known addresses | Fallback where multicast is filtered |
| Manual `ip:port` | Fallback for routed LANs; the key still has to match |
| SSDP, WS-Discovery, broadcast | Not used: no benefit over mDNS here |
| DNS-SD unicast | Not used: needs DNS administration |

When the addresses of a computer change, the search starts anew on the interfaces it has then, without touching connections. In the namespace tests (three runs each) finding a moved host again takes as long as in 0.1.4 on the same network (3.7 s), and 0.4 to 1.7 s longer when both sides or the unplugged host come back on another one (4.5 and 5.0 s).

Firewall: the host uses UDP **47631** (falls back to a random port if taken) and UDP 5353 for multicast. The installer adds an inbound rule for our executable only, for every network profile, because Windows may call a new Wi-Fi "public".

Android: a `MulticastLock` is held while the app or print dialog is active. The app targets API 36. Targeting API 37 makes `ACCESS_LOCAL_NETWORK` mandatory for any LAN traffic **[V: G1]**; that is a planned migration, not a surprise.

## 9. Print delivery pipeline

### 9.1 Steps

| # | Step | Where |
|---|---|---|
| 1 | User prints from any app | client |
| 2 | OS produces a PDF (Android) or PDF/PWG raster (Windows, CUPS) | client OS |
| 3 | Our service copies it to the **outbox** and `fsync`s, with a new job UUID and the settings | client |
| 4 | OS queue is told the job is accepted | client |
| 5 | Submit: header with UUID, size, BLAKE3 hash, settings. Host answers with the offset it already has | network |
| 6 | Body is sent from that offset, so an interrupted transfer resumes. The host tells twice a second how much has arrived, for the percentage in the apps | network |
| 7 | Host verifies hash, size, type, permission, quota; stores | host |
| 8 | Policies applied (force B&W, hold for release) | host |
| 9 | Driver settings built (§9.3), pages rendered and handed to the driver | host |
| 10 | Spooler job watched until it leaves the queue or reports an error | host |
| 11 | State pushed to the client | network |

**Where the time goes** (Windows Server 2025 on a GitHub runner, `tests/windows/long.ps1`, one run)

| | 10 pages of photos | 60 pages of text |
|---|---|---|
| What Windows sends | PDF, 17 MB | PDF, 1.3 MB |
| From the end of the program's printing until the host has it, same machine | 1.4 s | 1.5 s |
| Our drawing and the driver of the host: Print to PDF / MS Publisher Color / PCL6 | 14.9 / 8.9 / 3.5 s | 12.0 / 3.9 / 6.6 s |

Packing the documents again does not make them smaller (17.2 MB became 18.1 MB), so the transfer has no compression.

**Where rendering happens**

| | Pro | Con |
|---|---|---|
| Client, with vendor driver | Exact vendor dialog | Impossible on phones |
| **Host, from PDF** | One driver, installed once; works for vendor-only printers | We must render PDF |
| Printer-native PDF | Best quality, tiny | Few printers support it; not assumed |

### 9.2 No duplicates, no silent loss

The state machine is written to disk before each step:

`receiving → queued → (held) → printing → done | failed | cancelled`

* Submitting the same UUID twice returns the existing job.
* If the host dies in `printing`, paper may already have come out. The job becomes **`interrupted`** and waits for a person to choose *Print again* or *Discard*. It is never reprinted automatically.
* "Done" means the spooler finished. Most printers do not confirm that paper came out; we say so in the UI text.

### 9.3 "Same settings as the server"

```mermaid
flowchart TD
  D[Host's saved driver settings, incl. private vendor data] --> M
  P[Optional preset saved from the vendor dialog] --> M
  C[Only what the user changed on the client] --> M
  M[Merged DEVMODE] --> V[Validated by the driver] --> J[Job]
```

1. **Base** = the printer's current defaults on the host, read with `DocumentPropertiesW`. This includes private driver data, so a setting we do not even understand is still honoured.
2. **Preset** (optional): the host user opens the *vendor's own dialog* from Jambatan, sets anything (borderless, density, ICC profile, watermark) and saves it under a name such as "Glossy A6". Clients can pick it. This covers settings that a driver exposes nowhere else.
3. **Changes**: sent as `feature = option` pairs, using identifiers from the driver itself. Standard fields (paper, copies, colour, duplex, tray, media type, resolution) are written to `DEVMODE`; all others go through PrintTicket merge and validation.
4. The driver has the last word. If it alters or refuses something, the job report says which setting was not applied, rather than hiding it.

If the client changes nothing, no conversion happens and the host's settings are used bit for bit.

### 9.4 Custom paper size

* The range comes from `DC_MINEXTENT`/`DC_MAXEXTENT` (Windows) or the PPD's custom range (CUPS) and is sent to the client. The client shows width × height fields in mm, checks the range, and can save named sizes ("Receipt 80 × 200"). Saved sizes appear in Android's normal print dialog.
* Applying: (1) a driver paper within 1 mm is used directly; (2) otherwise `DMPAPER_USER` with width and length; (3) the result is **verified** by asking the driver for the physical page size; (4) if the driver ignored it, a form is created with `AddFormW` and selected; (5) if it still refuses, the job **fails with a clear message** instead of wasting paper.
* Version 4 drivers take the size through the PrintTicket (`psk:CustomMediaSize`) instead.
* Limit: a printer whose driver has no custom range cannot print custom sizes from the host either. Such drivers still report `DC_MINEXTENT`/`DC_MAXEXTENT`, namely the bounds of their named papers **[V: CI, six drivers of Windows]**. When the range is no larger than the named papers, Jambatan asks the driver for one unlisted size and offers the field only if the page really gets it. The older "MS Publisher Imagesetter" driver, whose range is larger, was given 80 × 200 mm and wrote a page of 227 × 567 pt, which is that size **[V: CI]**. For the unlisted size, no tested driver has answered yes so far.

### 9.5 Colour

* Same rule: driver defaults first, so an ICC profile or vendor colour mode set on the host applies.
* The client can change every colour feature the driver publishes: colour/greyscale/mono, quality, rendering intent, colour management owner, and vendor ones (vivid, photo, toner save).
* Rendering: embedded ICC profiles in the PDF are converted to sRGB by the renderer; bitmaps are tagged sRGB (`BITMAPV5HEADER`), and ICM is switched on when the host's settings ask Windows to manage colour.
* **Limits, stated plainly:** the pipeline is 8-bit sRGB. Colours outside sRGB are clipped, and CMYK PDFs are converted, so this is not a press-proofing workflow. The "original driver" mode (§4.6) avoids our colour path completely.

### 9.6 Vendor-only drivers

The printer needs a driver on the **host** only. If it prints from Notepad on the host, it prints from every client.

## 10. Document conversion

| Engine | Licence | Verdict |
|---|---|---|
| **hayro 0.10** (pure Rust, Dec 2026) | MIT/Apache | **Chosen.** Memory-safe on untrusted files, no DLL, 1,600-PDF regression suite. Authors note remaining robustness and performance work and no CMYK blending **[V: H1]** |
| PDFium | BSD | Best-tested fallback; vector output to GDI. Costs a native DLL. Kept behind the same `Renderer` interface as plan B |
| `Windows.Data.Pdf` | part of Windows | Only Windows; not testable elsewhere |
| Ghostscript | AGPL/commercial | Rejected: licence |

Rules: render at the driver's resolution, capped (600 dpi; 300 dpi above 20 pages) to stay far below the 350 MB page problem; one page in memory at a time; pages sent as tiles, blank tiles skipped, colourless tiles as 8-bit grey. Rendering runs with a page limit, time limit and panic isolation because the input is untrusted. On Linux/macOS hosts the PDF goes to CUPS unchanged.

Trade-off: raster output means larger spool files than vector and slightly softer hairlines than printing directly from the source app at 1200 dpi.

## 11. Rust technology stack

Versions checked on crates.io on 27 December 2026 **[V]**.

| Crate | Version | Last release | Role |
|---|---|---|---|
| `tokio` | 1.55.0 | 2026-12-20 | async runtime |
| `iroh` | 1.7.0 | 2026-12-10 | transport |
| `iroh-mdns-address-lookup` | 0.6.1 | 2026-10-20 | LAN discovery. In `vendor/` with one addition: the network interfaces to use |
| `windows` | 0.101.0 | 2026-11-30 | Win32 |
| `windows-service` | 0.8.1 | 2026-05-08 | service control |
| `ipp` | 8.0.0 | 2026-10-25 | IPP encoding |
| `hyper` | 1.13.1 | 2026-12-07 | loopback HTTP |
| `hayro` | 0.10.0 | 2026-12-07 | PDF rendering |
| `serde`, `serde_json` | 1.0.230, 1.0.157 | 2026-12 | messages, storage |
| `blake3` | 1.8.9 | 2026-12-01 | integrity |
| `egui`/`eframe` | 0.38.1 | 2026-12-15 | desktop UI |
| `tray-icon` | 0.29.0 | 2026-12-23 | tray |
| `qrcode` | 0.15.0 | 2026-11-19 | pairing QR |
| `jni` | 0.22.5 | 2026-12-15 | Android bridge |

**Desktop UI**

| | Rust | Size | Notes |
|---|---|---|---|
| **egui** (chosen) | 100 % | 6.6 MB total in P3 | MIT/Apache, one `.exe`, repaints only on change |
| Slint 1.19 | Rust + DSL | similar | Nicer native look; GPL / royalty-free with attribution / commercial licence conflicts with "full ownership" simplicity |
| Iced 0.14 | 100 % | larger | Last release Dec 2025 |
| Tauri 2.13 | Rust + web | small + WebView2 | HTML/JS front end, more RAM |
| Dioxus 0.7 | Rust + webview | | Same as Tauri |

**Storage**: plain files, one folder per job (`job.json` + `document`), written with atomic rename, and an append-only `history.jsonl`. A shop produces tens of jobs a day; a database adds a C dependency and nothing else. Move to SQLite (`rusqlite` 0.44) if history passes about 100,000 rows. **Encoding**: length-prefixed JSON headers with raw binary bodies; readable in logs and forward-compatible. `postcard`/`bincode` save bytes that do not matter next to a PDF.

Evaluated and not used: `axum`, `reqwest`, `quinn`, `rustls` (used inside iroh), `socket2`, `mdns-sd`, `zeroconf`, `if-addrs`, `sqlx`, `bincode`, `postcard`.

## 12. Cargo workspace

The request suggested thirteen crates. Five are enough; each has one reason to change.

```
crates/core      types: capabilities, settings, jobs, protocol messages, pairing link, file store
crates/engine    printer backends (windows, cups, virtual) and renderers (pdf, pwg, image)
crates/node      iroh endpoint, host engine, client engine (outbox, reconnect), control API
crates/agent     loopback IPP server and RAW listener for desktop clients
apps/desktop     one executable: window, service, command line
apps/android     Kotlin app: PrintService, pairing, print options; native/ is its JNI library
installer/       NSIS script
docs/  tests/
```

Contracts:

* `engine::Backend`: `list()`, `caps(printer)`, `print(printer, document, settings, progress)`, `cancel()`. The platform boundary. Windows, CUPS and a virtual printer (writes PNG pages, used by tests) implement it.
* `node::Host` / `node::Client`: async API with an event stream; know nothing about any UI.
* `engine::isolated`: the only way the node talks to a backend on a desktop computer. A printer driver is the maker's code inside our process, so it runs in a child process (`jambatan driver`) with 30 s to answer; if it hangs or crashes, the child is replaced and only that printer shows a problem. Names of printers are listed before any driver is asked.
* `Node::call(method, json)`: every user interface uses this one interface. The desktop window reaches it over loopback HTTP with a token, whether the engine is a service or in-process; the Android app through JNI.

## 13. Protocol specification

ALPN `jambatan/1`. QUIC, TLS 1.3, both sides authenticated by raw public key. One bidirectional stream per request: `u32` big-endian length, JSON header (max 1 MiB), then an optional body.

| Request | Reply | Notes |
|---|---|---|
| `hello {device_name, platform, version}` | `{host_name, version, paired, relay, addrs}` | Only call allowed besides `pair` for unpaired devices |
| `pair {secret?, device_name}` | `ok` / `pending` / `denied` | `pending`: waits for approval on the host |
| `printers {}` | list with full capabilities and `caps_rev` | |
| `submit {job, hold}` | `{offset}` then body then `{state}` | Idempotent by UUID |
| `jobs {}` / `job {id}` | states | Only the caller's jobs |
| `cancel {id}` | `ok` | |
| `release {id, pin}` | `ok` | Held jobs |
| `retry {id}` | `ok` | Failed or interrupted jobs, only on request |
| `options {printer, settings}` | capabilities | What the driver allows together with these choices |
| `ping {}` | `ok` | |
| `watch {}` | stream of events | Printer list, printer status, job state; also proves liveness |

Errors: `{code, message}` with codes `unpaired`, `forbidden`, `not_found`, `too_large`, `bad_format`, `quota`, `hash_mismatch`, `no_space`, `busy`, `internal`.
Heartbeat is QUIC keep-alive. Unknown JSON fields are ignored; breaking changes get a new ALPN.

**Capabilities**

```jsonc
{ "features": [ { "id": "color", "name": "Color", "group": "color", "default": "color",
                  "options": [ {"id":"color","name":"Color"}, {"id":"mono","name":"Black and white","blocked":true} ] },
                { "id": "pt:…Darkness", "name": "Darkness", "group": "quality", "section": "Print head",
                  "value": {"kind":"number","min":0,"max":30,"whole":true,"unit":""} } ],
  "media":    [ { "id": "9", "name": "A4", "w_um": 210000, "h_um": 297000 } ],
  "custom_media": { "min_w_um": 76000, "max_w_um": 216000, "min_h_um": 127000, "max_h_um": 1200000 },
  "presets":  [ { "id": "…", "name": "Glossy A6" } ] }
```

`color`, `duplex`, `tray`, `media-type`, `resolution` and `collate` have fixed identifiers; every other setting keeps the driver's own. `blocked` marks what the driver refuses together with the present choices. Typed values travel as `Custom.<value>` or, for PINs and passwords, `Secret.<value>`, which is never stored in history.

**Pairing link**: `jambatan://pair/<base32(JSON: host key, one-time secret, name, relay, addresses)>`.

## 14. Security architecture

### 14.1 Controls

| Threat | Control |
|---|---|
| Eavesdropping, tampering | TLS 1.3 in QUIC, end to end, also through relays |
| Fake host | Client dials a key; a different machine cannot answer for it |
| Unknown device prints | Allow-list of device keys on the host. Unpaired devices can only `hello` and `pair` |
| Pairing secret stolen | 128-bit, single use, 10 minutes, constant-time comparison, rate-limited |
| Replay | TLS session keys; no 0-RTT data accepted; job UUIDs are idempotent |
| Lost phone | Revoke the key; open connections are closed |
| Malicious file | Memory-safe parsers, size/page/time limits, magic-byte check; RAW only if the host allows it for that device |
| Disk filling | Job size limit (default 200 MB), per-device queue limit, free-space check |
| Leftover documents | Documents deleted after completion (failed ones after 24 h); history keeps metadata only |
| Web page attacking loopback ports | Bearer token on the control API; `Host` check and `application/ipp` required on the IPP agent |
| A false update, also from a stolen GitHub account | Signature by a key that is not on GitHub; only higher versions; one https address in the program |
| Secret key theft on the host | Folder readable only by SYSTEM and Administrators; `0600` on Unix; app-private storage on Android |

No custom cryptography: Ed25519/TLS 1.3 from iroh/rustls, BLAKE3 for integrity, OS random numbers.

### 14.2 Threat model

*In scope:* other devices on the same Wi-Fi, internet attackers, hostile relay, malicious documents, a paired but curious user (sees only own jobs).
*Out of scope:* an administrator on the host (can always read what is printed), other local users of a client PC sending jobs to its loopback printer, malware on the phone, firmware of the printer.
*Exposure:* the host has no open internet port. Its key is not secret, but knowing it only allows `hello`.

## 15. UI / UX

**Desktop, first question**: two large boxes, *Server* (has the printer) and *Client* (uses it). Until one is chosen nothing is shared, and a client never shares. A version without this choice that already had devices goes on as a server. A connected client adds the server's printers to its system by itself. The printers that it adds are never shared onwards.

**Desktop, one window, four pages**: *Share my printers* (toggle per printer, "Add phone or PC" with QR), *Use a printer* (nearby and paired hosts, add to Windows, printer settings), *Jobs* (both directions, cancel, retry, release), *Settings* (name, internet mode, keep awake, start with Windows, limits). Malay and English. A client has no *Share* page.

Minimising or closing the window ends its process, because a hidden window keeps its memory. The icon next to the clock brings it back with the same page and size. It stays open while something typed or chosen there would be lost. Only one window opens at a time: a lock belongs to it, and a further start shows it and ends. Clicks on the icon start at most one program, also while the window is still opening or on its way out. In the Windows test, six clicks opened six windows with 0.1.1 (the file in the GitHub release 0.0.2), which had no such lock. Since 0.1.2 they open one; up to 0.1.3 a click at the moment of minimising could be lost, which 0.1.4 corrects.

Up to 0.1.5, *Close* under the QR code froze the window: the code asked for a lock that it already held. Sharing went on, because that is another process. It was seen on the Linux build of the window; the code is the same on Windows, where it was not reproduced. Since 0.1.6 the page works on a copy, and a test presses the button.

**Android**: *Printers* (paired hosts with live state), *Scan QR*, *Print a file* with **all** driver settings, *Jobs*. In every other app the printers appear in the normal Android print dialog; its "More options" button opens our full settings page (`advancedPrintOptionsActivity` **[V: G2]**).

Android requires the user to switch on a print service once in system settings; an app cannot do that for itself **[V: G2]**. The app opens the right settings page.

Wording rule: no IP addresses, keys or ports on normal screens. "Waiting for *Shop PC*. It will print when the PC is back."

**Premium-equivalent functions** are in the *Advanced* section of the host: device permissions, quota, cost, forced B&W/duplex, hold with PIN, history, CSV.

## 16. Performance

| Metric | Target | Measured in CI |
|---|---|---|
| Host idle RAM / CPU | < 40 MB service, < 0.5 % CPU | working set / private, Windows Server 2025 without a graphics card: service 24 / 6 MB, tray 18 / 3 MB, window 63 / 95 MB while it is open and nothing when minimised. A process with printer drivers comes on top only while they are asked. In 0.1.1 it was 42 / 10, 48 / 6 and 62 / 275 MB, always. CPU not measured |
| App on the phone | none | 46 MB PSS (Android 15 emulator) |
| Window start | < 1 s | not measured |
| LAN discovery | < 3 s | 0.4 s to pair on one switch (Linux namespaces) |
| Recovery after network change | < 10 s | 0.1 to 4.2 s until the page is out |
| Submit overhead before first page | < 2 s for a 1 MB PDF on LAN | not measured |
| Render | > 1 page/s at 300 dpi A4 | not measured |

Printer drivers run in a process of their own, which ends after ten seconds without a question. Windows announces changes of printers and jobs, so the service looks by itself only every five minutes, and every five seconds while a job prints. The icon next to the clock reads the user's printer settings only after they have changed, or after ten minutes.

Strategy: documents are streamed to disk, never held whole during transfer; one page bitmap at a time; one print worker per printer, transfers concurrent; blocking spooler calls on dedicated threads because Microsoft documents that they may block **[V: M6]**.

Load tests: 1, 5, 10 clients; several printers; 100 MB PDF; cut connection mid-transfer; host kill during receive and during print.

## 17. Testing and compatibility matrix

| Level | What | Where |
|---|---|---|
| Unit | settings merge, IPP mapping, PWG decoder, pairing, store | every platform |
| Integration | host + client in one process, virtual printer | CI Linux + Windows |
| Network | namespaces: IP change, subnet change, link loss, mid-transfer cut, host restart; two servers and one client on a cable and Wi-Fi | Linux |
| Windows real spooler | list, capabilities, custom size, colour, print through "Microsoft Print to PDF"; IPP class driver queue (P4) | Windows CI runner |
| CUPS | driverless queue to our agent; host printing through CUPS-PDF | Linux |
| Android | unit tests; instrumented test on an emulator | CI (needs KVM) |
| **People with hardware** | below | user / testers |

Hardware matrix (needs real devices): USB, Wi-Fi, Ethernet; HP, Canon, Epson, Brother; one mono laser, one colour inkjet, one 58/80 mm receipt or label printer; A4, A5, Letter, 4×6, custom; colour/mono; simplex/duplex long/short; copies; borderless.
Fault matrix: host offline, printer offline, USB unplugged, spooler stopped, client crash, host crash, corrupted file, disk full, unsupported format.
Pass rule for every fault: no corrupted queue, no automatic duplicate, a message a non-technical person understands.

## 18. Build, installer, distribution

* Windows: `x86_64-pc-windows-gnu` cross-build from Linux (P3) or MSVC on Windows. Profile: `lto`, `opt-level = "s"`, stripped, **unwinding kept** (panic isolation; also required by the Android DNS code **[V: I4]**).
* Android: `cargo-ndk`, ABIs arm64-v8a, armeabi-v7a, x86_64; min API 26, target 36.
* Installer: **NSIS**, because it can be built on any OS. MSI (WiX) for managed fleets later. MSIX is not used for now: service install and spooler administration from its container are unproven for us **[A]**.
* The installer asks before each system change, and the uninstaller reverses it: program files, service, firewall rule for our `.exe`, start entry. Uninstall offers to keep or delete data.
* Windows shows the maintainer, Muhammad Nazmi bin Badrul Hisham, as the publisher in its list of apps and in the properties of `jambatan.exe`. This is a text and not a code signature, so SmartScreen still warns (since 0.1.6).
* **Admin is needed only for**: installing the service, firewall rule, adding a Windows queue, creating a paper form (done by the service). Sharing from the window app without the service needs no admin.
* Code signing: unsigned builds trigger SmartScreen. Needs a certificate bought by the owner (recurring cost; the only one, and optional).
* Updates: from the latest release on GitHub, once a day or on request; never silent. The end of `Jambatan-Setup.exe` holds the version and the SHA-256 of both files, signed with the RSA key that signs the Android app (`installer/sign.py`, `crates/node/src/update.rs`). The apps read only that end, by a range request, and compare its version with their own, so the name of the release does not matter. After a click the file is loaded, checked, and handed to the installer of the system, which asks the user. Unsigned, changed and older files are refused. On Windows the user's own program loads the file and keeps it locked between the check and the start; the service never runs a download.
* The installer's `/S /UPDATE` keeps the service and the firewall rule as they are, present or absent, and opens the window again.

User steps: download → install → "This PC has the printer" → scan the QR with the phone → print.

## 19. Roadmap

The most important proof of concept is **Phase 2**: does a document sent over the network come out of the real Windows spooler with the right paper and colour, and does Windows accept our loopback IPP printer? UI work follows it.

| # | Phase | Work | Crates | Main risk | Acceptance | Size |
|---|---|---|---|---|---|---|
| 1 | Research | this document, P1–P3 | | wrong assumptions | reviewed spec | M |
| 2 | Windows PoC | GDI print, capabilities, custom size, IPP queue on a Windows runner | windows, ipp | P4 fails → fall back to original-driver mode and "print a file" | PDF from "Microsoft Print to PDF" has correct size; queue installs | M |
| 3 | Spooler integration | all of §4.2 | windows | driver quirks | caps list equals driver dialog on test printers | L |
| 4 | Host service | store, workers, service | windows-service | Session 0 | survives reboot without login | M |
| 5 | Discovery and reconnect | endpoint, mDNS, relay | iroh | multicast filtered by Wi-Fi | §16 recovery target in namespace test | M |
| 6 | Client | pairing, outbox | | | job sent while host is off prints later | M |
| 7 | Transport | §13 with resume | iroh, blake3 | | cut at 50 % resumes | M |
| 8 | OS integration | IPP agent, Android PrintService | ipp, jni | class driver limits | print from Word and Chrome | L |
| 9 | Jobs and settings | §9 | hayro | | crash tests, no duplicates | L |
| 10 | Security | §14 | | | unpaired device can do nothing | M |
| 11 | Advanced management | quota, policy, hold, reports | | scope creep | | M |
| 12 | UI | desktop, Android | egui | | non-technical user pairs in < 2 min | L |
| 13 | Performance | §16 measurements | | | published numbers | M |
| 14 | Installer | NSIS, signing | | SmartScreen | clean install/uninstall | M |
| 15 | Compatibility | §17 hardware matrix | | hardware access | matrix filled in | L |

Dependencies: 2→3→4; 5→6→7; (4,7)→8→9; 10 runs alongside 6; 12 after 8; 13–15 last.

### 19.1 Cross-platform

| Platform | Host | Client |
|---|---|---|
| Windows 10/11 | primary | IPP or original driver |
| Linux | CUPS backend (PDF passes straight through) | driverless CUPS queue to the agent |
| macOS | same CUPS commands; untested **[A]** | same **[A]** |
| Android 8+ | no | yes |
| iOS | no | later: needs AirPrint or a native app |

Only `engine::Backend` and queue installation are platform code.

## 20. Final recommendation

### 20.1 Decision

Build a key-addressed, store-and-forward print bridge: **iroh** for transport, **the host's own driver** as the authority on settings, **PDF rendered on the host**, a **loopback IPP agent** on client PCs, and a thin **PrintService** app on Android. One Rust executable for the desktop, no cloud account, no subscription.

### 20.2 What this will not do

* Print while the host PC is off or asleep. The job waits.
* Connect two different networks with no reachable relay when hole punching fails.
* Give a printer abilities that its driver on the host does not have.
* Guarantee colour beyond 8-bit sRGB in the PDF path.
* Work at the printer's own panel (needs vendor hardware SDKs).

### 20.3 Open unknowns

| | Unknown | Resolved by |
|---|---|---|
| U1 | Microsoft IPP Class Driver with our loopback server | **Resolved**: installs with `Add-Printer -IppURL` and prints |
| U2 | Which IPP options (custom size, vendor) that driver displays | **Partly resolved**: no custom range, own sizes by name work. Vendor options: a desktop PC |
| U3 | Quality of `PTGetPrintCapabilities` from old vendor drivers | Phase 15 hardware |
| U4 | Multicast on specific phones and routers | Phase 15 |
| U5 | hayro on unusual real-world PDFs | Phase 15; PDFium is plan B |

---

## Sources

PaperCut (all fetched 27 Dec 2026)
* S1 [Troubleshooting](https://www.papercut.com/help/manuals/mobility-print/troubleshooting/), S1b [Known host](https://www.papercut.com/help/manuals/mobility-print/set-up/configure/discover-printers-known-host/)
* S2 [System requirements](https://www.papercut.com/help/manuals/mobility-print/set-up/system-requirements/)
* S3 [How it works](https://www.papercut.com/help/manuals/mobility-print/how-it-works/), S3a [Print job delivery](https://www.papercut.com/help/manuals/mobility-print/how-it-works/print-job-delivery/), S3b [Printer discovery](https://www.papercut.com/help/manuals/mobility-print/how-it-works/printer-discovery/)
* S4 [FAQ](https://www.papercut.com/help/manuals/mobility-print/faq/)
* S5 [Cloud Print overview](https://www.papercut.com/help/manuals/mobility-print/setting-up-cloud-print-for-mobility-print/cloud-print-overview/), [Cloud Print security](https://www.papercut.com/help/manuals/mobility-print/setting-up-cloud-print-for-mobility-print/cloud-print-security/)
* S6 [NG and MF difference](https://www.papercut.com/kb/Main/DifferenceBetweenNGandMF/), S7 [PaperCut NG](https://www.papercut.com/products/ng/), S8 [What product to use when](https://www.papercut.com/help/manuals/mobility-print/overview/what-product-to-use-when/)

Microsoft
* M1 [End of servicing plan for third-party printer drivers](https://learn.microsoft.com/en-us/windows-hardware/drivers/print/end-of-servicing-plan-for-third-party-printer-drivers-on-windows)
* M2 [Windows protected print mode](https://learn.microsoft.com/en-us/windows/modern-print/windows-protected-print-mode/more-information-on-windows-protected-print-mode-for-enterprises-and-developers)
* M3 [Add-Printer](https://learn.microsoft.com/en-us/powershell/module/printmanagement/add-printer), M4 [Q&A: add an IPP queue with protected print mode](https://learn.microsoft.com/en-au/answers/questions/2114382/add-a-local-ipp-printer-queue-programmatically-or)
* M5 [Printing from a Windows service](https://learn.microsoft.com/en-us/archive/blogs/dsui_team/printing-from-a-windows-service)
* M6 [StartDocPrinter](https://learn.microsoft.com/en-us/windows/win32/printdocs/startdocprinter)
* [EnumPrinters](https://learn.microsoft.com/en-us/windows/win32/printdocs/enumprinters), [DeviceCapabilities](https://learn.microsoft.com/en-us/windows/win32/api/wingdi/nf-wingdi-devicecapabilitiesa), [DEVMODE](https://learn.microsoft.com/en-us/windows/win32/api/wingdi/ns-wingdi-devmodea), [DocumentProperties](https://learn.microsoft.com/en-us/windows/win32/printdocs/documentproperties), [AddForm](https://learn.microsoft.com/en-us/windows/win32/printdocs/addform), [PTGetPrintCapabilities](https://learn.microsoft.com/en-us/windows/win32/api/prntvpt/nf-prntvpt-ptgetprintcapabilities), [PTConvertPrintTicketToDevMode](https://learn.microsoft.com/en-us/windows/win32/api/prntvpt/nf-prntvpt-ptconvertprinttickettodevmode), [PTMergeAndValidatePrintTicket](https://learn.microsoft.com/en-us/windows/win32/api/prntvpt/nf-prntvpt-ptmergeandvalidateprintticket)

Standards
* P1 [PWG 5100.14 IPP Everywhere 1.1](https://ftp.pwg.org/pub/pwg/candidates/cs-ippeve11-20200515-5100.14.pdf), [PWG 5102.4 PWG Raster](https://ftp.pwg.org/pub/pwg/candidates/cs-ippraster10-20120420-5102.4.pdf), [RFC 8011](https://www.rfc-editor.org/rfc/rfc8011.txt), [CUPS overview](https://openprinting.github.io/cups/doc/overview.html)

Android
* G1 [Local network permission](https://developer.android.com/privacy-and-security/local-network-permission), G2 [PrintService](https://developer.android.com/reference/android/printservice/PrintService), [MediaSize](https://developer.android.com/reference/android/print/PrintAttributes.MediaSize), [Target API requirement](https://developer.android.com/google/play/requirements/target-sdk)

iroh, renderer
* I1 [Relays](https://docs.iroh.computer/concepts/relays), I2 [NAT traversal](https://docs.iroh.computer/concepts/nat-traversal), I3 [iroh-relay README](https://github.com/n0-computer/iroh/blob/main/iroh-relay/README.md), I4 [iroh DNS on Android](https://docs.rs/iroh/latest/iroh/dns/struct.DnsResolver.html), [Local discovery](https://docs.iroh.computer/connecting/local-discovery), [repository](https://github.com/n0-computer/iroh)
* H1 [hayro](https://github.com/LaurenzV/hayro), [pdfium-render](https://github.com/ajrcarey/pdfium-render), [windows-rs](https://github.com/microsoft/windows-rs), [ipp.rs](https://github.com/ancwrd1/ipp.rs), [egui](https://github.com/emilk/egui)
