# QTONZ CONNECT — administrator guide

Installing: `docs/ops/deployment.md`. Firewall and router: `docs/ops/firewall.md`,
`docs/ops/router-udp-relay.md`. This guide covers running the organization.

## 1. What an administrator is

There is no server. "The organization" is a signing key created on the first
administrator's computer. That key signs each device's authorization, the employee
directory, the revocation list and the policy. Every device checks those signatures
itself. An administrator is a person whose device holds an authorization with the
administrator role.

**Export the organization key** (Admin ▸ Organization) as soon as the organization
exists, with a strong passphrase, and keep the file offline like a master key.

* If it is **lost** (the only administrator computer dies with no export), nobody
  new can ever be enrolled and nobody can be revoked. The organization must be
  created again and every device re-enrolled.
* If it is **stolen** with its passphrase, the thief can authorize devices. There is
  no key rotation: the remedy is, again, a new organization.

Import the key on a second administrator's enrolled computer so that one failure
does not lock you out.

## 2. Enrolling people

1. The employee starts the application and chooses Join.
2. Admin ▸ Pending shows the request and a short code. Confirm with the employee, by
   voice, that their screen shows the same code. This is what stops someone else on
   the LAN from enrolling as them. Do not approve on the strength of a name.
3. Choose the employee record and approve.

For a rollout, pre-authorization tokens (Admin ▸ Employees) let a device join without
the code comparison: the token is the secret, so hand it over privately and let it
expire.

An administrator computer must be on for anyone to join. Switch "accept enrollment"
off when you are not expecting anyone.

## 2a. Department channels

A department channel is a standing conversation for one department. Nobody manages
its members: whoever the directory lists in the department is in the channel. When
you move someone to another department under Administration ▸ Employees ▸ Edit, they
join the channels of the new department, with their history, and stop receiving those
of the old one. Deactivating someone takes them out of every channel.

Who may *create* channels is your decision: tick **Channels** for that person under
Administration ▸ Employees. Nobody has it by default, including administrators; tick
your own row if you want to create channels yourself. Unticking it stops that person
creating new channels and leaves the ones they created in place.

Things to know before you rely on it:

* You, as administrator, are in a channel only if you are in its department. Creating
  a channel for another department does not let you read it.
* Moving someone out does not remove what their computer already received.
* A person who joins a department sees the channel's earlier messages, except those
  written by people who have since left the department.
* A channel cannot be renamed or removed in this version.

## 3. Removing access

* **Revoke a device** (lost laptop): that device is refused by every other device.
* **Deactivate an employee** (left the company): all their devices are refused.

Both take effect on each device **when it receives the new list**, which happens
within seconds for devices that are on and at next start for the rest. Admin ▸
Propagation shows, per device, which version it has acknowledged. A device shown as
behind has not got it yet: until it does, it may still accept the revoked device.
This cannot be forced; there is no server to push from.

Revoking does not erase what is already stored on the revoked device.

## 4. Policy

Admin ▸ Policy publishes settings to every device: networks to announce to, seed
peers, the message edit window, the automatic download limit. Same propagation rule
as above. Notes:

* Ports in the policy are **not** applied, by design: a port change that reached only
  some devices would cut them off from the rest. Change ports per device.
* There is no file size limit.
* Users' own network entries are never removed by policy.

## 5. Networks and VLANs

New installations announce themselves to the office networks compiled into the build
(`docs/ops/deployment.md` §6) in addition to their own. A directed broadcast reaches
another VLAN only if the router forwards it. Where it does not, name one always-on
computer per VLAN as a seed peer in the policy; once any device reaches it, addresses
spread to the others automatically.

Network Settings ▸ Diagnostics on any device shows what it sends, what answers, and
why packets were dropped.

## 6. Logs and diagnostics

Each device keeps its own security log (failed authentications, refused devices,
enrollment, administrator actions). Admin ▸ Devices can read a connected device's
log; the device records that you read it. The log has no message text. Diagnostics ▸
Export report produces a file to attach to a support request.

Administrators **cannot read other people's conversations**. An administrator's
device holds only the conversations that administrator is a member of.

## 7. Backups and retention

* Each device backs up its own database locally (Profile/Messages ▸ Backups) and can
  restore it; after a restore it catches up from peers.
* There is no central archive and no central deletion. A message exists on its
  members' devices for as long as they keep it. If the company must retain or delete
  records centrally, this product does not do that.
* A replaced computer: enroll the new one, then revoke the old device. History from
  conversations returns from the other members' devices as they connect; files return
  only while some device still has them.

## 8. Security limits you should know and state to management

1. Encryption is between devices (TLS 1.3), not end-to-end. Each member's device holds
   readable history.
2. The message database is not encrypted on disk. Turn on BitLocker, FileVault or
   LUKS on every computer.
3. Revocation is not instant for devices that are off (§3).
4. The organization key is the single root of trust and cannot be rotated (§1).
5. Names, device ids and ports are visible to anything on the LAN in discovery
   packets. Message content never is.
6. Availability depends on computers being on: a message between two people whose
   computers are never on at the same time is never delivered.
7. Someone controlling the network (ACLs, VLAN isolation) can stop the messenger from
   working. They cannot read or forge messages.
8. On Windows, Microsoft's WebView2 runtime makes its own Internet connections when
   the Internet is reachable (`tests/scenarios/RESULTS.md`, scenario 18).

The state of each control is in `docs/ops/security-checklist.md`; what has and has
not been tested is in `tests/scenarios/RESULTS.md`. Read both before rolling out: at
the time of writing the product has been tested on a single Windows PC only.
