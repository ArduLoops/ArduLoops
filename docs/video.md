# Video

**Controller → Setup → Video** shows the picture from the vehicle. Choose the source, look at the preview, then open it in a window. The window stays open on every page, goes full screen, and can move to a separate window on another monitor. The camera button on the mission map opens it too. The button in the window's header changes the source. On a phone, which has no Setup, use that.

The video does not go through the flight controller or the telemetry link. It needs its own link. Do not fly by this picture: its delay changes with the link.

| Source | For | What to enter |
| --- | --- | --- |
| **USB or HDMI** (computer only) | An analog USB receiver, an HDMI capture stick on the output of digital goggles, a webcam | The camera from the list |
| **WebRTC** | A server on the companion computer, such as MediaMTX | The WHEP address: `http://192.168.1.10:8889/cam/whep` |
| **RTSP** | Network cameras, SIYI, Herelink | `rtsp://name:password@host:port/path` |
| **UDP (OpenIPC)** | OpenIPC, wfb-ng, OpenHD | The port, 5600 by default |

## OpenIPC and wfb-ng

OpenIPC sends the video in one of two ways:

- **APFPV**: the camera is an ordinary Wi-Fi access point. Connect the computer or phone to its network. No other hardware is needed. The [standard firmware](https://docs.openipc.org/use-cases/fpv/apfpv/apfpv/) sends the video to `192.168.0.10`, so the device needs that address in the camera's network.
- **wfb-ng**: the radio is not ordinary Wi-Fi, so a computer or phone does not receive it by itself. A receiver with a supported USB Wi-Fi adapter takes the signal and sends the video on as RTP over UDP.

| Receiver | Runs on | What to set in it |
| --- | --- | --- |
| [Aviateur](https://github.com/OpenIPC/aviateur) | This computer: Windows, macOS, Linux | **Forward RTP** and a port. It then does not show the video itself |
| [PixelPilot](https://github.com/OpenIPC/PixelPilot) | Another Android phone | **UDP Forwarding**, with the address of the device with ArduLoops. It stops in the background, so it cannot run on the same phone |
| [wfb-ng](https://github.com/svpcom/wfb-ng) | A Linux board | The address of the device with ArduLoops |

Enter the same port here. wfb-ng and OpenIPC use 5600. fpv4win does not work with ArduLoops: it sends the video only to its own player.

The source's settings list these programs under **Programs that work with this source**. A phone does not see the desktop ones.

One program at a time can listen on the port. Close QGroundControl or another player first.

## Codecs

RTSP and UDP take H.264 and H.265. H.264 plays everywhere. H.265 plays where the system has a decoder for it; when it has none, ArduLoops says so, and the camera must be set to H.264. MPEG-TS and MJPEG do not play.

ArduLoops asks for RTSP over TCP first and changes to UDP when the camera refuses.
