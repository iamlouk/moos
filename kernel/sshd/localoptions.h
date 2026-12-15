/* kernel/sshd/localoptions.h — dropbear compile-time config for the moosk
 * port (included via options.h when built with -DLOCALOPTIONS_H_EXISTS).
 * Single-session, exec-channel-only server over the moosk TCP stack:
 * no fork/pty, no pubkey/PAM, no forwarding, ed25519 host key only,
 * password auth only. */
#ifndef MOOSK_SSHD_LOCALOPTIONS_H
#define MOOSK_SSHD_LOCALOPTIONS_H

#define DROPBEAR_SERVER 1
#define DROPBEAR_CLIENT 0

/* session model */
#define DROPBEAR_SVR_MULTIUSER 0
#define DROPBEAR_REEXEC 0
#define DROPBEAR_PLUGIN 0
#define DROPBEAR_FUZZ 0
#define DROPBEAR_DELAY_HOSTKEY 0

/* auth: password only */
#define DROPBEAR_SVR_PASSWORD_AUTH 1
#define DROPBEAR_SVR_PAM_AUTH 0
#define DROPBEAR_SVR_PUBKEY_AUTH 0
#define DROPBEAR_SVR_PUBKEY_OPTIONS 0

/* channels: exec only, no pty, no forwarding, no sftp */
#define DROPBEAR_SVR_LOCALTCPFWD 0
#define DROPBEAR_SVR_REMOTETCPFWD 0
#define DROPBEAR_SVR_LOCALSTREAMFWD 0
#define DROPBEAR_SVR_AGENTFWD 0
#define DROPBEAR_X11FWD 0
#define DROPBEAR_SFTPSERVER 0

/* host key + signature algos: ed25519 only */
#define DROPBEAR_ED25519 1
#define DROPBEAR_RSA 0
#define DROPBEAR_ECDSA 0
#define DROPBEAR_DSS 0
#define DROPBEAR_SK_KEYS 0

/* kex: curve25519 + ecdh only (drop the PQ hybrids, they are big) */
#define DROPBEAR_CURVE25519 1
#define DROPBEAR_ECDH 1
#define DROPBEAR_SNTRUP761 0
#define DROPBEAR_MLKEM768 0
#define DROPBEAR_DH_GROUP1 0
#define DROPBEAR_DH_GROUP1_CLIENTONLY 0
#define DROPBEAR_DH_GROUP14_SHA256 1
#define DROPBEAR_DH_GROUP14_SHA1 0
#define DROPBEAR_DH_GROUP16 0

/* ciphers/macs: aes-ctr + chacha20, sha2-256 hmac */
#define DROPBEAR_AES128 1
#define DROPBEAR_AES256 1
#define DROPBEAR_3DES 0
#define DROPBEAR_CHACHA20POLY1305 1
#define DROPBEAR_ENABLE_CTR_MODE 1
#define DROPBEAR_ENABLE_CBC_MODE 0
#define DROPBEAR_ENABLE_GCM_MODE 0
#define DROPBEAR_SHA1_HMAC 0
#define DROPBEAR_SHA1_96_HMAC 0
#define DROPBEAR_SHA2_256_HMAC 1
#define DROPBEAR_SHA2_512_HMAC 0

#define DROPBEAR_URANDOM_DEV "/dev/urandom"
#define DROPBEAR_DEFPORT "2222"

#endif
