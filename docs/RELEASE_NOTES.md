# Release notes

The workflow puts the part about a version on its release page.

## 0.1.1

- `AS-Router-Setup.exe` installs the program for your Windows account, in Arabic or English. It adds
  the program to the Start menu, and Windows can uninstall it. No administrator is needed.
- `as-router.exe` still works without being installed. Both update themselves in the same way.

## 0.1.0

The first release. AS Router manages the Wi-Fi access list of a D-Link DSL-224 router from Windows,
without its web page.

- See the devices on the network, and allow or block one with a click.
- *Allow listed* first shows your devices. It adds the ones you choose, and only then turns the mode
  on, so that you do not lock yourself out.
- Give the devices your own names. They stay on this computer.
- A change counts as done only after the program has read it back from the router.
- The password is kept only if you choose *Save*, and then in the Windows Credential Manager.
- The program looks for a new version when it starts, and installs it only when you click. Every
  update is signed.

Download `as-router.exe` and open it. Nothing has to be installed. The program is not signed with a
Windows certificate, so Windows may ask before the first start.
