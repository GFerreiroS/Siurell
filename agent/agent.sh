#!/bin/sh
# Sends this machine's status to the dashboard: processor, memory, disks, temperature and network.
# Read-only: it changes nothing and doesn't need root. Requires Linux, awk and curl.
#
#   SIURELL_URL     dashboard address, for example http://100.64.0.1:8080
#   SIURELL_TOKEN   key for this machine
#   SIURELL_INTERVAL   seconds between reports (10)
#   SIURELL_EXTRA   program that prints a JSON object with your own data (/usr/local/bin/siurell-extra)
#
# "siurell-agent --show" prints what it would send, without sending it.
#
# "siurell-agent --services" runs apart and as root: every minute it tells which Docker containers and systemd
# services are running, and how long the services of the dashboard take to answer. It changes nothing either.
# "siurell-agent --services --show" prints what it finds, without sending it.
set -u
export LC_ALL=C
pausa=${SIURELL_INTERVAL:-10}
extra=${SIURELL_EXTRA:-/usr/local/bin/siurell-extra}

# Texto de la entrada como cadena JSON, o null si no hay.
cadena() {
	tr -d '\000-\037' | awk '{ gsub(/\\/, "\\\\"); gsub(/"/, "\\\""); t = t $0 }
		END { gsub(/^ +| +$/, "", t); print (t == "" ? "null" : "\"" substr(t, 1, 150) "\"") }'
}

# Contadores de los que se calcula la diferencia: segundos encendida, procesador y bytes de red.
contadores() {
	awk '{ print "t", $1 }' /proc/uptime
	awk '/^cpu/ { libre = $5 + $6; todo = 0; for (i = 2; i <= 9; i++) todo += $i
		printf "%s %.0f %.0f\n", $1, todo - libre, todo }' /proc/stat
	# Solo tarjetas de verdad: puentes, túneles y contenedores contarían dos veces lo mismo.
	for red in /sys/class/net/*; do
		[ -e "$red/device" ] || continue
		echo "red $(cat "$red/statistics/rx_bytes") $(cat "$red/statistics/tx_bytes")"
	done | awk '{ rx += $2; tx += $3 } END { printf "red %.0f %.0f\n", rx, tx }'
}

# Grados del procesador, o null. Primero su sensor propio; si no, la zona térmica más caliente.
temperatura() {
	for sensor in /sys/class/hwmon/hwmon*; do
		case $(cat "$sensor/name" 2>/dev/null) in
		coretemp | k10temp | zenpower | cpu_thermal | cpu-thermal) cat "$sensor"/temp*_input 2>/dev/null ;;
		esac
	done | mayor && return
	for zona in /sys/class/thermal/thermal_zone*; do
		case $(cat "$zona/type" 2>/dev/null) in
		*[cC][pP][uU]* | *soc* | *SOC* | *pkg* | *core* | *big* | *little*) cat "$zona/temp" 2>/dev/null ;;
		esac
	done | mayor && return
	cat /sys/class/thermal/thermal_zone*/temp 2>/dev/null | mayor || echo null
}
mayor() {
	awk '$1 > m && $1 < 150000 { m = $1 } END { if (m) printf "%.1f\n", m / 1000; exit !m }'
}

# Lo que no cambia mientras la máquina está encendida.
modelo=$(awk -F ': ' '/^(model name|Model)/ { print $2; exit }' /proc/cpuinfo | cadena)
[ "$modelo" != null ] || modelo=$(cat /proc/device-tree/model /sys/class/dmi/id/product_name 2>/dev/null | cadena)
sistema=$( (. /etc/os-release && echo "$PRETTY_NAME") 2>/dev/null | cadena)
fijo="\"hostname\":$(cadena </proc/sys/kernel/hostname),\"os\":$sistema,\"cpu_model\":$modelo"
fijo="$fijo,\"kernel\":$(uname -r | cadena),\"arch\":$(uname -m | cadena)"

estado() { # CONTADORES_ANTES CONTADORES_AHORA
	printf '{%s,' "$fijo"
	printf '%s\nahora\n%s\n' "$1" "$2" | awk '
		$1 == "ahora" { ahora = 1; next }
		!ahora { a[$1] = $2; b[$1] = $3; next }
		$1 == "t" { segundos = $2 - a["t"]; next }
		$1 == "red" {
			if (segundos > 0 && $2 >= a["red"] && $3 >= b["red"])
				red = sprintf(",\"net_rx\":%.0f,\"net_tx\":%.0f", ($2 - a["red"]) / segundos, ($3 - b["red"]) / segundos)
			next
		}
		{
			todo = $3 - b[$1]; uso = todo > 0 ? ($2 - a[$1]) * 100 / todo : 0
			uso = sprintf("%.1f", uso < 0 ? 0 : uso > 100 ? 100 : uso)
			if ($1 == "cpu") cpu = uso; else nucleos = nucleos (nucleos == "" ? "" : ",") uso
		}
		END { printf "\"cpu\":%s,\"cores\":[%s]%s,", cpu, nucleos, red }'
	awk '{ printf "\"load\":%s,", $1 }' /proc/loadavg
	awk '{ printf "\"uptime_secs\":%.0f,", $1 }' /proc/uptime
	awk '{ sub(":", "", $1); m[$1] = $2 }
		END {
			libre = "MemAvailable" in m ? m["MemAvailable"] : m["MemFree"] + m["Buffers"] + m["Cached"]
			printf "\"mem_total_kib\":%.0f,\"mem_used_kib\":%.0f,", m["MemTotal"], m["MemTotal"] - libre
			printf "\"swap_total_kib\":%.0f,\"swap_used_kib\":%.0f,", m["SwapTotal"], m["SwapTotal"] - m["SwapFree"]
		}' /proc/meminfo
	# Discos locales. Un mismo disco montado varias veces sale una sola vez.
	{ df -Pkl 2>/dev/null || df -Pk 2>/dev/null; } | awk '
		NR > 1 && ($1 ~ /^\/dev\// || $6 == "/") && $1 !~ /^\/dev\/loop/ && $6 !~ /^\/(boot|snap|efi)/ && $2 > 0 && !visto[$1]++ && n < 16 {
			donde = $6; for (i = 7; i <= NF; i++) donde = donde " " $i
			gsub(/[\\"]/, "", donde)
			printf "%s{\"mount\":\"%s\",\"total_kib\":%.0f,\"used_kib\":%.0f}", (n++ ? "," : "\"disks\":["), donde, $2, $2 - $4
		}
		END { printf "%s", (n ? "]," : "") }'
	if [ -x "$extra" ] && datos=$("$extra") && [ -n "$datos" ]; then
		printf '"info":%s,' "$datos"
	fi
	printf '"temp_c":%s}\n' "$(temperatura)"
}

# Lo que trae cualquier Linux o es de la propia máquina: no interesa verlo en el dashboard.
normales='accounts-daemon|acpid|alsa.*|anacron|anydesk|apparmor|apport.*|auditd|avahi-.*|blk-availability|bluetooth|bolt'
normales="$normales|chrony|chronyd|clamav-.*|cloud-.*|cockpit.*|colord|console-.*|containerd|cron|crond|crio|cups.*|dbus.*"
normales="$normales|dashboard-.*|siurell.*|dhcpcd.*|display-manager|dnsmasq|docker|dracut.*|e2scrub.*|emergency|exim4?|fail2ban"
normales="$normales|firewalld|fstrim|fwupd.*|gdm.*|geoclue|getty@.*|gnome-.*|google-.*|gpm|gssproxy|haveged|hv-.*|ifup@.*"
normales="$normales|irqbalance|iscsid?|iwd|kerneloops|keyboard-setup|libvirt.*|lightdm|lm-sensors|lvm2-.*|lxcfs"
normales="$normales|mcelog|mdadm.*|mdmonitor|ModemManager|multipathd|netdata-updater|NetworkManager.*|networkd-dispatcher"
normales="$normales|networking|nftables|nscd|nslcd|ntp.*|nvidia-.*|oddjobd|open-vm-tools|opendkim|openvswitch|oracle-.*"
normales="$normales|packagekit|pcscd|plymouth.*|podman|polkit.*|postfix.*|power-profiles-daemon|qemu-guest-agent|rc-local"
normales="$normales|resolvconf|rng.*|rpc.*|rsyslog|rtkit-daemon|saslauthd|sddm|sendmail|serial-getty@.*|smartd|smartmontools"
normales="$normales|snap[.]oracle.*|snapd.*|speech-dispatcher|spice-vdagentd|ssh|sshd|sshd?@.*|sssd.*|switcheroo-control"
normales="$normales|sysstat.*|syslog.*|system-config.*|systemd-.*|tailscaled?|thermald|tuned.*|udisks2|ufw|unattended-upgrades"
normales="$normales|unbound|upower|user@.*|usbmuxd|uuidd|vgauth|virt.*|vmtoolsd|waagent|walinuxagent|whoopsie|wpa_supplicant.*"
normales="$normales|xrdp-sesman|zfs-.*|zramswap"

# Contenedores en marcha: tipo, nombre, imagen, si va mal, direcciones en las que atiende y lo que dicen sus
# etiquetas (nombre, dirección, descripción, logo y grupo). Falla si no se sabe.
contenedores() {
	sabe=
	columnas='{{.Names}}\t{{.Image}}\t{{.Status}}\t{{.Ports}}'
	etiquetas=
	for etiqueta in name href description icon group; do
		etiquetas="$etiquetas\t{{or (.Label \"siurell.$etiqueta\") (.Label \"homepage.$etiqueta\")}}"
	done
	for programa in docker podman; do
		command -v "$programa" >/dev/null 2>&1 || continue
		# No todas las versiones de Podman saben leer etiquetas así.
		lista=$("$programa" ps --format "$columnas$etiquetas" 2>/dev/null) ||
			lista=$("$programa" ps --format "$columnas" 2>/dev/null) || continue
		sabe=1
		printf '%s\n' "$lista" | awk -F '\t' '$1 != "" {
			n = split($4, trozos, /, */); donde = ""
			for (i = 1; i <= n; i++) {
				if (trozos[i] !~ /->.*\/tcp/) continue
				sub(/->.*/, "", trozos[i]); sub(/-[0-9]+$/, "", trozos[i])
				donde = donde " " trozos[i]
			}
			printf "docker\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n", $1, $2, $3 ~ /unhealthy/ ? 1 : 0, donde, $5, $6, $7, $8, $9
		}'
	done
	[ -n "$sabe" ]
}

# Lo mismo con los servicios de systemd: los del sistema y los que cada persona tiene en su carpeta.
servicios() {
	unidades=$(systemctl list-units --type=service --state=running --no-legend --plain --no-pager 2>/dev/null) || return 1
	propias=$(for carpeta in /home/*/.config/systemd/user /root/.config/systemd/user; do
		[ -d "$carpeta" ] || continue
		uid=$(stat -c %u "$carpeta") || continue
		for grupo in "/sys/fs/cgroup/user.slice/user-$uid.slice/user@$uid.service/app.slice"/*.service; do
			nombre=${grupo##*/}
			[ -f "$carpeta/$nombre" ] && [ -d "$grupo" ] || continue
			echo "$nombre loaded active running $(sed -n 's/^Description=//p' "$carpeta/$nombre" | head -n 1)"
		done
	done 2>/dev/null)
	# De cada puerto abierto, qué servicio lo atiende.
	abiertos=$(ss -ltnpH 2>/dev/null | awk '{ donde = $4; resto = $0
		while (match(resto, /pid=[0-9]+/)) { print donde, substr(resto, RSTART + 4, RLENGTH - 4); resto = substr(resto, RSTART + RLENGTH) } }' |
		sort -u | while read -r donde pid; do
			sed -n "s|.*/\\([^/]*\\.service\\).*|\\1 $donde|p" "/proc/$pid/cgroup" 2>/dev/null | head -n 1
		done | sort -u)
	printf '%s\npuertos\n%s\n' "$abiertos" "$unidades
$propias" | awk -v normales="^($normales)\$" '
		$0 == "puertos" { lista = 1; next }
		!lista { donde[$1] = donde[$1] " " $2; next }
		NF < 4 || $1 !~ /\.service$/ { next }
		{
			clave = $1; nombre = $1; sub(/\.service$/, "", nombre)
			if (nombre ~ normales || visto[nombre]++) next
			$1 = $2 = $3 = $4 = ""; sub(/^ +/, "")
			printf "system\t%s\t%s\t0\t%s\n", nombre, $0 == "" ? nombre : $0, donde[clave]
		}'
}

# Cómo se entra a cada puerto: https, http o nada. Se pregunta una vez y se recuerda en $entradas.
entrada() { # DIRECCIÓN:PUERTO
	direccion=${1%:*} puerto=${1##*:}
	case $direccion in
	127.* | "[::1]" | "[::ffff:127."*) return ;; # solo se llega desde la propia máquina
	0.0.0.0 | "*" | "[::]" | "::" | "") direccion=127.0.0.1 ;;
	*%*) direccion=${direccion%%%*} ;;
	esac
	sabido=$(printf '%s' "$entradas" | sed -n "s/^$puerto //p" | head -n 1)
	if [ -z "$sabido" ]; then
		sabido=nada
		for forma in https http; do
			codigo=$(curl -ks -o /dev/null --noproxy '*' --max-time 3 -w '%{http_code}' "$forma://$direccion:$puerto/" 2>/dev/null)
			[ "${codigo:-000}" = 000 ] || { sabido=$forma; break; }
		done
		entradas="$entradas$puerto $sabido
"
	fi
	[ "$sabido" = nada ] || encontrada="$sabido $puerto"
}

# {"checked":["docker","system"],"services":[…]} en $encontrado
descubre() {
	mirado='' lineas=''
	parte=$(contenedores) && { mirado='"docker"'; lineas=$parte; }
	parte=$(servicios) && { mirado="$mirado${mirado:+,}\"system\""; lineas="$lineas
$parte"; }
	# Con una marca en lugar del tabulador: `read` se salta los tabuladores seguidos y descolocaría lo vacío.
	marca=$(printf '\001')
	completas=''
	while IFS=$marca read -r tipo nombre detalle mal donde etiquetas; do
		[ -n "$nombre" ] || continue
		encontrada=''
		for sitio in $donde; do
			entrada "$sitio"
			[ -z "$encontrada" ] || break
		done
		completas="$completas$tipo$marca$nombre$marca$detalle$marca$mal$marca$encontrada$marca$etiquetas
"
	done <<-FIN
		$(printf '%s' "$lineas" | tr '\t' '\001')
	FIN
	encontrado=$(printf '%s' "$completas" | awk -F "$marca" '
		function texto(s, max) { s = substr(s, 1, max ? max : 150); gsub(/[\001-\037]/, "", s); gsub(/\\/, "\\\\", s); gsub(/"/, "\\\"", s); return "\"" s "\"" }
		BEGIN { split("name href description icon group", nombres, " ") }
		NR <= 150 {
			printf "%s{\"kind\":%s,\"name\":%s,\"about\":%s", (NR > 1 ? "," : ""), texto($1), texto($2), texto($3)
			if ($4 == 1) printf ",\"unhealthy\":true"
			if (split($5, web, " ") == 2) printf ",\"scheme\":\"%s\",\"port\":%d", web[1], web[2]
			dicho = ""
			for (i = 1; i <= 5; i++)
				if ($(5 + i) != "") dicho = dicho (dicho == "" ? "" : ",") "\"" nombres[i] "\":" texto($(5 + i), 500)
			if (dicho != "") printf ",\"labels\":{%s}", dicho
			printf "}"
		}')
	encontrado="{\"checked\":[$mirado],\"services\":[$encontrado]}"
}

# Lo que tarda en responder cada servicio, en milisegundos. Entran líneas «id dirección».
tiempos() {
	while read -r id direccion; do
		medida=$(curl -ks -o /dev/null --proto '=http,https' --max-time 5 -w '%{http_code} %{time_total}' -- "$direccion" 2>/dev/null)
		case $medida in "" | 000*) continue ;; esac
		echo "$id ${medida#* }"
	done | awk '{ printf "%s\"%s\":%.0f", (NR > 1 ? "," : "{"), $1, $2 * 1000 } END { print (NR ? "}" : "{}") }'
}

envia() { # RUTA JSON: deja la respuesta y, en la última línea, el código
	printf 'Authorization: Bearer %s\n' "$SIURELL_TOKEN" |
		curl -sS --max-time 15 -w '\n%{http_code}' -H @- -H 'Content-Type: application/json' \
			"${SIURELL_URL%/}/api/v1/$1" -d "$2" 2>&1
}

if [ "${1:-}" = --services ]; then
	entradas='' vueltas=0 fallo=''
	if [ "${2:-}" = --show ]; then
		descubre
		printf '%s\n' "$encontrado"
		exit
	fi
	: "${SIURELL_URL:?the dashboard address is missing}" "${SIURELL_TOKEN:?the key for this machine is missing}"
	while :; do
		descubre
		respuesta=$(envia found "$encontrado")
		if [ "${respuesta##*
}" = 200 ]; then
			[ -z "$fallo" ] || echo "The dashboard is responding again."
			fallo=''
			medidas=$(printf '%s\n' "${respuesta%
*}" | grep . | tiempos)
			[ "$medidas" = '{}' ] || envia latency "$medidas" >/dev/null
		else
			[ -n "$fallo" ] || echo "Could not send: $respuesta" >&2
			fallo=1
		fi
		# Cada hora se vuelve a mirar cómo se entra a cada puerto.
		vueltas=$((vueltas + 1))
		[ $((vueltas % 60)) -ne 0 ] || entradas=''
		sleep 60
	done
fi

antes=$(contadores)
if [ "${1:-}" = --show ] || [ "${1:-}" = --ver ]; then
	sleep 1
	estado "$antes" "$(contadores)"
	exit
fi
: "${SIURELL_URL:?the dashboard address is missing}" "${SIURELL_TOKEN:?the key for this machine is missing}"

fallo=
sleep 1
while :; do
	ahora=$(contadores)
	# La clave va por la entrada estándar para que no se vea en la lista de procesos.
	respuesta=$(printf 'Authorization: Bearer %s\n' "$SIURELL_TOKEN" |
		curl -sS --max-time 8 -w '%{http_code}' -H @- -H 'Content-Type: application/json' \
			"${SIURELL_URL%/}/api/v1/machine" -d "$(estado "$antes" "$ahora")" 2>&1)
	if [ "$respuesta" = 204 ]; then
		[ -z "$fallo" ] || echo "The dashboard is responding again."
		fallo=
		espera=$pausa
	else
		# Un aviso por avería, no uno cada diez segundos.
		[ -n "$fallo" ] || echo "Could not send: $respuesta" >&2
		fallo=1
		espera=30
	fi
	antes=$ahora
	sleep "$espera"
done
