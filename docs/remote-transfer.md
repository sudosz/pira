# Remote inspection and download boundary

Pira's SFTP support is read-only **metadata browsing**, not file transfer. With a pinned direct SFTP profile, `pira remote browse` lists a folder, `summarize` summarizes one folder without recursion, and `inspect-file` identifies one exact child in a bounded listing of its parent. The latter's review is offline; approving that review permits one parent listing against the same reviewed profile, pins and path. It does not permit opening a file.

Both the `inspect-file` review and result carry this scope:

```json
{
  "operation": "parent_metadata_listing",
  "identity_verified": false,
  "confinement_verified": false,
  "content_read": false,
  "transfer_authorized": false
}
```

Size and timestamp are server-reported metadata, not a stable object identifier. A matching server key authenticates the server endpoint; it does not authenticate a file, attest to its root policy, or make a directory listing an authorization to copy. Pira asks rclone to hide reported symbolic links from listings; neither that filter nor a path-based metadata check proves that a later open would stay inside the reviewed export or select the same object. The current backend does not offer those guarantees to Pira, so there is no download, upload, or remote cleanup action.

## Check a prospective local destination

If planning a download, add `--destination` to the existing inspection. Choose
an absolute new filename in an existing directory:

```sh
pira remote --config /path/to/rclone.conf inspect-file my-server /exports/report.pdf \
  --known-hosts /path/to/known_hosts --destination /path/to/existing-folder/report.pdf
```

This first check is offline. It refuses an occupied name, missing parent or
linked directory. Repeating the command with the same `--destination` and its
own `--approve` token checks the local name again before listing the remote
parent. The result can report the remote size and a local name that was absent
when checked. It does not create or open the destination for writing, check
write access or available space, or reserve the name. It never opens or
downloads the remote file. An inspection approval without a destination does
not apply to the destination variant.

## What a future download backend must prove

The first supported transfer should be one explicit remote regular file into a new local file. Keep ordinary SFTP profiles and the listing-only command unchanged until the following hold:

- **Bound to an export:** a supported server/backend contract enforces a specific read-only export and rejects links throughout path resolution for the open itself. A starting folder, a successful open, or a client-side canonical path is not evidence of enforcement. A trusted dedicated export can provide the server-side boundary, but read-only alone does not bind the file to its reviewed identity.
- **Bound to an object:** use a versioned immutable export/object reference or another supported stable identity that can be bound to the review and checked against the same opened handle. Verify regular-file attributes on that handle before any content reads, keep that handle for the complete read, and refuse unavailable or ambiguous identity/attributes. A later content digest only checks bytes, not where the open occurred or what it was allowed to read.
- **Separate approval and bounded copy:** review the pinned profile, export, exact source version/path, destination, and size/time limits in a distinct operation. Never consume a listing approval. Stage privately, verify the complete read, and publish without replacing an existing destination. Cancel or fail closed without publishing partial output. Do not add uploads, moves, or deletes as implied permissions.
- **Acceptance:** in disposable loopback fixtures, prove the supported backend reads the reviewed file and nothing else, refuses unverified scope/identity without content reads, and never clobbers a destination or publishes a partial file. Exercise both positive and refusal cases through the user-facing entry point before enabling it.

The [OpenSSH SFTP server manual](https://man.openbsd.org/sftp-server.8) distinguishes the starting directory from read-only mode, and [the sshd configuration manual](https://man.openbsd.org/sshd_config#ChrootDirectory) documents an example of server-side root confinement. [libssh's SFTP API](https://api.libssh.org/stable/group__libssh__sftp.html) illustrates handle-based attributes and reads; those operations are not, on their own, an export-policy or reviewed-identity guarantee.
