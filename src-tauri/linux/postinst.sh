#!/bin/sh
# Shown after the .deb is installed. Nothing is changed on the system here: opening
# firewall ports is the administrator's decision.
set -e

cat <<'EOF'

QTONZ CONNECT is installed.

Other computers reach this one on three ports (defaults; changeable in the app under
Network Settings):

    37020/udp   discovery
    37021/tcp   messaging
    37022/tcp   file transfer

If a firewall is enabled on this computer, allow them, for example with ufw:

    sudo ufw allow 37020/udp
    sudo ufw allow 37021/tcp
    sudo ufw allow 37022/tcp

The application never needs internet access.

EOF

exit 0
