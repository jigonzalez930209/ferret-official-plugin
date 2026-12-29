# Docker

The services of a Docker Compose project, without opening a terminal.

## First steps

1. Open the folder of the project, the one with `compose.yml` or `docker-compose.yml`.
2. Right-click on an empty place and choose **Docker: Services**. It is also in the toolbar, and in the menu of the file.

## What you see

Each service with its state, the address to open it from this computer and its image.

| Mark | Meaning |
|---|---|
| ● | Running |
| … | Starting, restarting or paused |
| × | It failed, or it runs but says that it is not well |
| ○ | Stopped, or never started |

The buttons **start**, **stop** and **restart** the whole project, and **Logs** shows the last lines of all its services. **What They Use** tells the processor, the memory, the network and the disk of each one at that moment.

With several services, each one is below with its button **Only This One**, to start it, stop it, restart it or read what it writes without touching the others.

## In My PC

The **Docker** card says which projects have something running, in any folder, and how many of their services: `●` all of them, `…` only some, `×` one is not well. It looks again every minute.

## Good to know

- It needs Docker with Compose, and your user must be allowed to use it. If not, the plugin tells you what to do.
- **If you have Podman and not Docker**, it uses Podman, with `podman-compose` or Docker Compose. On Linux, start its service once: `systemctl --user enable --now podman.socket`.
- **Start** downloads the images that are missing, which can take minutes. It runs what the project says: start only those you trust.
- **Stop** deletes nothing: the containers and their data stay there.
