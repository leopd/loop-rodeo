#!/bin/bash

tmux new-session -A -s vk "cd adev/vibe-kanban && make dev-server; exec bash"

