# Security

Please don't open a public issue for a vulnerability. Use **Report a vulnerability** in the Security tab of this
repository: only the maintainers see it.

Say which version you use, how to reproduce it and what someone could do with it. Only the latest version gets fixes.

What to keep in mind when installing it:

- It has a single password. Whoever knows it sees the addresses of all your services.
- Machine keys can only report the services of their own machine; they can't read anything from the rest.
- Connecting a machine over SSH never saves the password or key. [What it does](docs/install.md#connecting-machines-over-ssh),
  and how to turn it off.
- Access to the Docker socket is access to the whole machine. [How to limit it](docs/install.md#docker-access).
- If you open it to the internet, do it with HTTPS, or better, through a VPN.
