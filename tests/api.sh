#!/bin/sh
# Prueba de extremo a extremo de la API con el servidor real. Necesita curl y jq.
# SIURELL_BIN=ruta usa ese binario en lugar de compilar el servidor.
set -u
umask 022
raiz=$(cd "$(dirname "$0")/.." && pwd) || exit 1

for orden in curl jq; do
	command -v "$orden" >/dev/null || { echo "Falta $orden." >&2; exit 1; }
done

bin=${SIURELL_BIN:-}
if [ -z "$bin" ]; then
	bin=$(
		cd "$raiz" && cargo build -q -p siurell-server >&2 &&
			cargo metadata --format-version 1 --no-deps | jq -r '.target_directory + "/debug/siurell"'
	)
fi
[ -x "$bin" ] || { echo "No hay un binario que ejecutar: ${bin:-no se ha podido compilar}" >&2; exit 1; }

tmp=$(mktemp -d) || exit 1
pid=
trap '[ -z "$pid" ] || kill -9 "$pid" 2>/dev/null; rm -rf "$tmp"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM HUP

mkdir "$tmp/datos" "$tmp/web"
web=$raiz/dist
if [ ! -f "$web/index.html" ]; then
	web=$tmp/web
	echo '<!doctype html><title>Prueba</title>' >"$web/index.html"
fi

# Un puerto en el que ahora mismo no responde nadie (curl termina con 7).
while :; do
	puerto=$((20000 + $(od -An -N2 -tu2 /dev/urandom) % 12000))
	curl -q -s --noproxy '*' --max-time 2 -o /dev/null "http://127.0.0.1:$puerto/"
	[ $? -eq 7 ] && break
done
base=http://127.0.0.1:$puerto
export SIURELL_SELF_NAME= SIURELL_DOCKER=
export SIURELL_COMPONENTS="$tmp/componentes.json"
export SIURELL_LISTEN="127.0.0.1:$puerto" SIURELL_DATA_DIR="$tmp/datos" SIURELL_WEB_DIR="$web"

# --- Servidor ---

arranca() {
	"$bin" >>"$tmp/log" 2>&1 &
	pid=$!
	intentos=0
	until [ "$(curl -q -s --noproxy '*' --max-time 2 "$base/healthz")" = ok ]; do
		intentos=$((intentos + 1))
		if ! kill -0 "$pid" 2>/dev/null || [ "$intentos" -gt 150 ]; then
			echo "FALLO  el servidor no arranca. Su log:"
			cat "$tmp/log"
			exit 1
		fi
		sleep 0.1
	done
}

# para [-9]
para() {
	kill "${1:--TERM}" "$pid"
	wait "$pid" 2>/dev/null
	pid=
}

# La contraseña llega por la entrada estándar, como en el servidor.
pon_clave() {
	printf '%s\n' "$1" | "$bin" set-password >"$tmp/set-password" 2>&1
}

# --- Peticiones: dejan el código en $codigo; el cuerpo y las cabeceras, en $tmp ---

# pide MÉTODO RUTA [opciones de curl]
pide() {
	metodo=$1 ruta=$2
	shift 2
	# curl no toca el archivo si la respuesta no tiene cuerpo.
	: >"$tmp/cuerpo"
	: >"$tmp/cabeceras"
	codigo=$(curl -q -s --noproxy '*' --max-time 60 -o "$tmp/cuerpo" -D "$tmp/cabeceras" \
		-w '%{http_code}' -X "$metodo" "$@" "$base$ruta")
}

# envia MÉTODO RUTA JSON [opciones de curl]
envia() {
	metodo=$1 ruta=$2 json=$3
	shift 3
	pide "$metodo" "$ruta" -H 'Content-Type: application/json' --data-binary "$json" "$@"
}

# admin MÉTODO RUTA [JSON]: con la sesión de $jar y $csrf.
admin() {
	if [ $# -gt 2 ]; then
		envia "$1" "/api/v1$2" "$3" -b "$jar" -c "$jar" -H "X-CSRF-Token: $csrf"
	else
		pide "$1" "/api/v1$2" -b "$jar" -c "$jar" -H "X-CSRF-Token: $csrf"
	fi
}

# entra ARCHIVO_DE_COOKIES CONTRASEÑA [opciones de curl]
entra() {
	jar=$1
	json=$(jq -nc --arg password "$2" '{$password}')
	shift 2
	envia POST /api/v1/login "$json" -c "$jar" "$@"
	csrf=$(jq -r '.csrf_token // empty' "$tmp/cuerpo" 2>/dev/null)
}

# cabecera NOMBRE: su valor en la última respuesta.
cabecera() {
	tr -d '\r' <"$tmp/cabeceras" | sed -n "s/^$1: *//Ip"
}

# --- Comprobaciones ---

fallos=0
total=0

seccion() {
	printf '\n%s\n' "$1"
}

# es QUÉ ESPERADO RECIBIDO
es() {
	total=$((total + 1))
	if [ "$2" = "$3" ]; then
		printf 'ok     %s: %s\n' "$1" "$3"
	else
		fallos=$((fallos + 1))
		printf 'FALLO  %s: esperado %s, recibido %s\n' "$1" "$2" "${3:-nada}"
		# En GitHub se ve sin abrir el registro.
		[ -z "${GITHUB_ACTIONS:-}" ] ||
			printf '::error title=%s::expected %s, got %s\n' "$1" "$2" "$(printf '%s' "${3:-nothing}" | tr '\n' ' ')"
		return 1
	fi
}

# responde QUÉ "CÓDIGO [error.code]"
responde() {
	error=$(jq -r '.error.code // empty' "$tmp/cuerpo" 2>/dev/null)
	es "$1" "$2" "$codigo${error:+ $error}" || printf '       %s\n' "$(head -c 300 "$tmp/cuerpo")"
}

# campo QUÉ FILTRO_DE_JQ JSON_ESPERADO
campo() {
	es "$1" "$3" "$(jq -c "$2" "$tmp/cuerpo" 2>&1)"
}

# contiene QUÉ TEXTO_ESPERADO TEXTO: sin distinguir mayúsculas.
contiene() {
	if printf '%s' "$3" | grep -qiF -- "$2"; then
		es "$1" "$2" "$2"
	else
		es "$1" "$2" "$3"
	fi
}

clave1='una clave de prueba'
clave2='otra clave distinta'

seccion 'Sin contraseña'
arranca
pide GET /api/v1/session
responde 'La sesión se puede consultar siempre' 200
campo 'Falta crear la contraseña' '[.authenticated,.needs_setup,.csrf_token]' '[false,true,null]'
entra "$tmp/a" "$clave1"
responde 'No se puede entrar' '409 conflict'
for ruta in /overview /hosts /services /system; do
	pide GET "/api/v1$ruta"
	responde "$ruta exige sesión" '401 unauthorized'
done

seccion 'Rutas y cabeceras'
pide GET /api/v1/nada
responde 'Ruta desconocida de la API' '404 not_found'
pide DELETE /api/v1/session
responde 'Método no permitido' '405 method_not_allowed'
pide GET /services/orion/radio
responde 'Las rutas de la web sirven index.html' 200
contiene 'index.html es HTML' text/html "$(cabecera content-type)"
pide GET /healthz -H "X-Larga: $(printf '%020000d' 0)"
responde 'Cabecera de más de 16 KiB' 431
for ruta in / /api/v1/session /api/v1/overview; do
	pide GET "$ruta"
	es "$ruta: X-Content-Type-Options" nosniff "$(cabecera x-content-type-options)"
	csp=$(cabecera content-security-policy)
	contiene "$ruta: la CSP limita los recursos" default-src "$csp"
	contiene "$ruta: no se puede incrustar en otra página" "frame-ancestors 'none'" "$csp"
	es "$ruta: lleva Referrer-Policy" sí "$([ -n "$(cabecera referrer-policy)" ] && echo sí || echo no)"
done
contiene 'La API no se guarda en caché' no-store "$(cabecera cache-control)"

seccion 'Crear la contraseña y entrar'
pon_clave corta && salida='sin error' || salida='con error'
es 'set-password rechaza una contraseña corta' 'con error' "$salida"
pide GET /api/v1/session
campo 'Sigue sin haber contraseña' .needs_setup true
pon_clave "$clave1"
es 'set-password guarda una válida' 0 $? || cat "$tmp/set-password"
pide GET /api/v1/session
campo 'El servidor en marcha se entera' '[.authenticated,.needs_setup,.csrf_token]' '[false,false,null]'
entra "$tmp/a" 'no es la contraseña'
responde 'Contraseña incorrecta' '401 invalid_password'
cookie=$(cabecera set-cookie)
es 'No se entrega ninguna cookie' ninguna "${cookie:-ninguna}"
# Tailscale Serve reenvía desde esta misma máquina y avisa de que se ha entrado por HTTPS.
entra "$tmp/https" "$clave1" -H 'X-Forwarded-Proto: https'
contiene 'La cookie por HTTPS lleva Secure' '; Secure' "$(cabecera set-cookie)"
entra "$tmp/a" "$clave1"
responde 'Contraseña correcta' 200
csrf_a=$csrf
campo 'Sesión iniciada' '[.authenticated,.needs_setup,(.csrf_token|type)]' '[true,false,"string"]'
cookie=$(cabecera set-cookie)
contiene 'La cookie no es visible para los scripts' HttpOnly "$cookie"
contiene 'La cookie no se envía desde otros sitios' SameSite=Strict "$cookie"
printf '%s' "$cookie" | grep -qi '; *secure' && segura=sí || segura=no
es 'La cookie por HTTP lleva Secure' no "$segura"
admin GET /session
campo 'La cookie identifica la sesión' '[.authenticated,.csrf_token]' "[true,\"$csrf\"]"

seccion 'Protección CSRF'
envia POST /api/v1/hosts '{"name":"Intruso"}' -b "$jar"
responde 'Sin la cabecera CSRF' '403 invalid_csrf'
envia POST /api/v1/hosts '{"name":"Intruso"}' -b "$jar" -H 'X-CSRF-Token: inventado'
responde 'Con un token inventado' '403 invalid_csrf'
envia POST /api/v1/hosts '{"name":"Intruso"}' -b "$jar" -H "X-CSRF-Token: $csrf" \
	-H 'Origin: https://malo.example'
responde 'Con un Origin ajeno' '403 forbidden'
envia POST /api/v1/hosts '{"name":"Intruso"}' -H "X-CSRF-Token: $csrf"
responde 'Con el token pero sin la cookie' '401 unauthorized'
# Que no busque logos en internet
admin PUT /preferences '{"no_logos":true}'
admin GET /hosts
campo 'No se ha creado nada' . '[]'
envia POST /api/v1/login "$(jq -nc --arg password "$clave1" '{$password}')" -H 'Origin: https://malo.example'
responde 'Entrar desde otra web' '403 forbidden'

seccion 'Máquinas'
envia POST /api/v1/hosts '{"name":"Orión","address":"192.0.2.10","tags":["Casa"]}' \
	-b "$jar" -H "X-CSRF-Token: $csrf" -H "Origin: $base"
responde 'Alta con el Origin propio' 201
campo 'Identificador a partir del nombre' '[.id,.name,.address,.tags,.service_count]' \
	'["orion","Orión","192.0.2.10",["casa"],0]'
admin POST /hosts '{"id":"vega","name":"Vega"}'
responde 'Alta con identificador propio' 201
admin POST /hosts '{"id":"orion","name":"Otra"}'
responde 'Identificador repetido' '409 conflict'
admin POST /hosts '{"name":"X","color":"rojo"}'
responde 'Campo desconocido' '400 invalid_payload'
admin POST /hosts '{"name":'
responde 'JSON mal formado' '400 invalid_payload'
contiene 'El error 400 se explica en inglés' "The JSON isn't valid" "$(cat "$tmp/cuerpo")"
admin POST /hosts '{"name":"  "}'
responde 'Nombre vacío' '422 validation'
admin POST /hosts "$(jq -nc '{name: "Grande", address: ("a" * 17000)}')"
responde 'Cuerpo de más de 16 KiB' '413 too_large'
admin PATCH /hosts/orion '{"name":"Orión 2"}'
responde 'Cambiar el nombre' 200
campo 'Lo omitido se conserva' '[.id,.name,.address,.tags]' '["orion","Orión 2","192.0.2.10",["casa"]]'
admin PATCH /hosts/orion '{"address":null}'
campo 'null vacía la dirección' '[.name,.address]' '["Orión 2",null]'
admin PATCH /hosts/nada '{"name":"X"}'
responde 'Editar una que no existe' '404 not_found'

seccion 'Servicios'
admin POST /services '{"host_id":"orion","name":"Radio","url":"https://radio.example.com/panel",
	"description":"Notas","icon":"shopping-bag","version":"1.0","repository":"ejemplo/radio",
	"docs_url":"https://docs.example.com/radio","tags":["notas"],"network":"WireGuard","favorite":true}'
responde Alta 201
campo 'Datos guardados' \
	'[.host_id,.id,.url,.description,.icon,.version,.repository,.docs_url,.tags,.network,.favorite]' \
	'["orion","radio","https://radio.example.com/panel","Notas","shopping-bag","1.0","ejemplo/radio","https://docs.example.com/radio",["notas"],"WireGuard",true]'
campo 'Valores iniciales' '[.source,.status,.last_seen,.alias,.archived,.maintenance,.sort_order]' \
	'["manual","unknown",null,null,false,false,0]'
admin POST /services '{"host_id":"orion","id":"radio","name":"Otro"}'
responde 'Repetido en la misma máquina' '409 conflict'
admin POST /services '{"host_id":"nada","name":"X"}'
responde 'En una máquina que no existe' '422 validation'
admin POST /services '{"host_id":"orion","name":"Malo","url":"javascript:alert(1)"}'
responde 'URL con javascript' '422 validation'
admin POST /services '{"host_id":"orion","name":"X","icon":"synology"}'
responde 'Icono que no está en el catálogo' '422 validation'
admin POST /services '{"host_id":"orion","name":"X","tags":["foo, bar"]}'
responde 'Etiqueta con coma' '422 validation'
admin POST /services '{"host_id":"orion","name":"X","status":"online"}'
responde 'Campo que no se puede enviar' '400 invalid_payload'
admin PATCH /services/orion/radio '{"url":"javascript:alert(1)"}'
responde 'URL con javascript al editar' '422 validation'
admin PATCH /services/orion/radio '{"url":null,"alias":"Mis notas"}'
responde 'Vaciar la URL y poner un alias' 200
campo 'null vacía y lo omitido se conserva' '[.url,.alias,.description,.tags,.favorite]' \
	'[null,"Mis notas","Notas",["notas"],true]'

admin PATCH /services/orion/radio '{"host_id":"vega"}'
responde 'Mover a otra máquina' 200
campo 'Conserva las preferencias' '[.host_id,.id,.alias,.favorite]' '["vega","radio","Mis notas",true]'
admin GET /services/orion/radio
responde 'Ya no está en la anterior' '404 not_found'
admin GET /services/vega/radio
responde 'Está en la nueva' 200
admin POST /services '{"host_id":"orion","name":"Radio"}'
responde 'El mismo identificador en otra máquina' 201
admin PATCH /services/orion/radio '{"host_id":"vega"}'
responde 'Mover donde ya existe' '409 conflict'

admin PATCH /services/vega/radio '{"archived":true}'
campo Archivar '[.archived,.alias]' '[true,"Mis notas"]'
admin GET /overview
responde Resumen 200
campo 'Incluye los archivados' \
	'[(.hosts|map([.id,.service_count])|sort),(.services|map([.host_id,.id,.archived])|sort)]' \
	'[[["orion",1],["vega",1]],[["orion","radio",false],["vega","radio",true]]]'

admin DELETE /hosts/vega
responde 'Borrar una máquina con un servicio archivado' '409 conflict'
admin DELETE /services/orion/radio
responde 'Borrar un servicio' 204
admin DELETE /services/orion/radio
responde 'Borrarlo otra vez' '404 not_found'
admin DELETE /hosts/orion
responde 'Borrar una máquina sin servicios' 204
admin GET /hosts
campo 'Queda la otra' 'map(.id)' '["vega"]'

seccion 'Reinicio y corte'
para
arranca
admin GET /services
responde 'La sesión sobrevive al reinicio' 200
campo 'Los datos también' 'map([.host_id,.id,.alias,.archived])' '[["vega","radio","Mis notas",true]]'
admin POST /services '{"host_id":"vega","name":"Último"}'
para -9
responde 'Alta justo antes de kill -9' 201
arranca
admin GET /services/vega/ultimo
responde 'El alta sigue ahí' 200

seccion 'Cambio de contraseña'
entra "$tmp/b" "$clave1"
responde 'Segunda sesión' 200
admin GET /overview
responde 'La segunda sesión funciona' 200
jar=$tmp/a csrf=$csrf_a
admin POST /password "$(jq -nc --arg new "$clave2" '{current: "no es la actual", $new}')"
responde 'La actual no es correcta' '403 forbidden'
admin POST /password "$(jq -nc --arg current "$clave1" '{$current, new: "corta"}')"
responde 'La nueva es corta' '422 validation'
admin POST /password "$(jq -nc --arg current "$clave1" --arg new "$clave2" '{$current, $new}')"
responde 'Cambio correcto' 204
admin PATCH /hosts/vega '{"address":"en casa"}'
responde 'La sesión que la cambia sigue abierta' 200
jar=$tmp/b
admin GET /overview
responde 'La otra sesión se cierra' '401 unauthorized'
entra "$tmp/b" "$clave1"
responde 'La contraseña anterior ya no sirve' '401 invalid_password'
entra "$tmp/b" "$clave2"
responde 'La nueva sí' 200

seccion 'En dos pasos'
codigo_de() {
	python3 -c "import base64,hmac,struct,sys,time
d=hmac.digest(base64.b32decode(sys.argv[1]),struct.pack('>Q',int(time.time())//30+int(sys.argv[2])),'sha1');o=d[19]&15
print('%06d'%((struct.unpack('>I',d[o:o+4])[0]&0x7fffffff)%1000000))" "$1" "$2"
}
csrf_b=$csrf jar=$tmp/a csrf=$csrf_a
admin GET /two-step
secreto=$(jq -r .secret "$tmp/cuerpo")
admin PUT /two-step "$(jq -nc --arg password "$clave2" --arg secret "$secreto" '{$password, $secret, code: "000"}')"
responde 'No se enciende sin un código bueno' '422 invalid_code'
admin PUT /two-step "$(jq -nc --arg password "$clave2" --arg secret "$secreto" --arg code "$(codigo_de "$secreto" 0)" '{$password, $secret, $code}')"
responde 'Encenderla' 200
recambio=$(jq -r '.codes[0]' "$tmp/cuerpo")
envia POST /api/v1/login "$(jq -nc --arg password "$clave2" '{$password}')"
responde 'La contraseña sola ya no basta' '401 code_needed'
envia POST /api/v1/login "$(jq -nc --arg password "$clave2" --arg code "$recambio" '{$password, $code}')"
responde 'Con un código de recuperación' 200
envia POST /api/v1/login "$(jq -nc --arg password "$clave2" --arg code "$recambio" '{$password, $code}')"
responde 'Que solo vale una vez' '401 invalid_code'
"$bin" two-step-off >/dev/null 2>&1
envia POST /api/v1/login "$(jq -nc --arg password "$clave2" '{$password}')"
responde 'Apagarla por consola' 200
admin GET /security
es 'Se ve dónde se ha entrado' 'false 1 127.0.0.1' "$(jq -r '"\(.two_step) \([.sessions[] | select(.current)] | length) \(.sessions[0].address)"' "$tmp/cuerpo")"
admin POST /passkeys/new '{"password":"no es esta"}'
responde 'Para añadir una clave de acceso hace falta la contraseña' '403 forbidden'
admin POST /passkeys/new "$(jq -nc --arg password "$clave2" '{$password}')"
responde 'Con ella, da un reto' 200
envia POST /api/v1/login/passkey '{"id":"YQ","client_data":"e30","authenticator_data":"YQ","signature":"YQ"}'
responde 'Una clave inventada no entra' '401 invalid_passkey'
jar=$tmp/b csrf=$csrf_b

seccion 'Salir'
# La copia conserva la cookie que curl borra al salir: el servidor también tiene que olvidarla.
cp "$tmp/b" "$tmp/copia"
pide POST /api/v1/logout -b "$jar"
responde 'Salir también exige la cabecera CSRF' '403 invalid_csrf'
admin POST /logout
responde Salir 204
jar=$tmp/copia
admin GET /overview
responde 'La cookie ya no vale' '401 unauthorized'
admin GET /session
campo 'Sin sesión' '[.authenticated,.needs_setup,.csrf_token]' '[false,false,null]'
jar=$tmp/a csrf=$csrf_a
admin GET /overview
responde 'Las demás sesiones siguen abiertas' 200
pon_clave "$clave1"
admin GET /overview
responde 'set-password cierra todas las sesiones' '401 unauthorized'

seccion 'Autorregistro'
entra "$tmp/a" "$clave1"
admin POST /hosts '{"name":"Lira"}'
admin POST /tokens '{"host_id":"no-existe"}'
responde 'Clave para una máquina que no existe' '422 validation'
admin POST /tokens '{"host_id":"lira"}'
responde 'Crear una clave' 201
clave_lira=$(jq -r .secret "$tmp/cuerpo") id_lira=$(jq -r .id "$tmp/cuerpo")
admin GET /tokens
es 'La lista no enseña la clave' null "$(jq -r '.[0].secret' "$tmp/cuerpo")"
# maquina RUTA JSON [CLAVE]
maquina() { envia POST "/api/v1/$1" "$2" -H "Authorization: Bearer ${3:-$clave_lira}"; }
maquina register '{"id":"web","name":"Web"}' inventada
responde 'Clave inventada' '401 invalid_token'
envia POST /api/v1/register '{"id":"web","name":"Web"}' -b "$tmp/a" -H "X-CSRF-Token: $csrf"
responde 'La sesión web no sirve para registrar' '401 invalid_token'
pide GET /api/v1/overview -H "Authorization: Bearer $clave_lira"
responde 'La clave no da acceso al panel' '401 unauthorized'
maquina heartbeat '{"id":"web"}'
responde 'Avisar sin haber registrado' '404 not_found'
maquina register '{"id":"web"}'
responde 'Primer registro sin nombre' '422 validation'
maquina register '{"id":"web","name":"Web","url":"javascript:alert(1)"}'
responde 'URL que no es http' '422 validation'
maquina register '{"id":"web","name":"Web","host_id":"orion"}'
responde 'Intentar registrar en otra máquina' '400 invalid_payload'
maquina register '{"id":"web","name":"Web","ttl_seconds":5}'
responde 'Duración fuera de rango' '422 validation'
admin GET /services/lira/web
responde 'Los intentos fallidos no dejan nada' '404 not_found'
maquina register '{"id":"web","name":"Web","url":"http://100.64.0.9:80/","version":"1"}'
responde 'Primer registro' 201
es 'Sin duración no se deduce el estado' 'lira unknown true' "$(jq -r '"\(.host_id) \(.status) \(.created)"' "$tmp/cuerpo")"
admin PATCH /services/lira/web '{"favorite":true,"alias":"Mi web","archived":true,"tags":["mia"]}'
maquina register '{"id":"web","name":"Web 2","tags":["suya"],"version":null,"ttl_seconds":30}'
responde 'Repetir actualiza' 200
es 'Con duración está encendido' online "$(jq -r .status "$tmp/cuerpo")"
admin GET /services/lira/web
es 'Las etiquetas puestas en la web mandan' '["mia"]' "$(jq -c .tags "$tmp/cuerpo")"
es 'Conserva lo omitido y las preferencias' 'Web 2|http://100.64.0.9/|null|Mi web|true|true|api' \
	"$(jq -r '"\(.name)|\(.url)|\(.version)|\(.alias)|\(.favorite)|\(.archived)|\(.source)"' "$tmp/cuerpo")"
maquina register '{"id":"web","via_tailscale":true}'
admin GET /services/lira/web
es 'Se entiende «via_tailscale», lo que había antes' Tailscale "$(jq -r .network "$tmp/cuerpo")"
admin PATCH /services/lira/web '{"network":"WireGuard"}'
maquina register '{"id":"web","via_tailscale":true}'
admin GET /services/lira/web
es 'Sin quitar la red elegida en la web' WireGuard "$(jq -r .network "$tmp/cuerpo")"
maquina register '{"id":"web","network":null}'
admin GET /services/lira/web
es 'Una red se puede quitar' null "$(jq -r .network "$tmp/cuerpo")"
maquina heartbeat '{"id":"web","status":"offline","version":"2"}'
es 'Aviso de caída' offline "$(jq -r .status "$tmp/cuerpo")"
maquina heartbeat '{"id":"web","status":"stale"}'
responde 'Estado que no se puede declarar' '422 validation'
python3 - "$tmp/datos/dashboard.db" <<'FIN'
import sqlite3, sys
db = sqlite3.connect(sys.argv[1])
db.execute("UPDATE services SET last_seen = '2020-01-01T00:00:00Z' WHERE host_id = 'lira'")
db.commit()
FIN
admin GET /services/lira/web
es 'Sin avisos pasa a «sin señal»' stale "$(jq -r .status "$tmp/cuerpo")"
maquina heartbeat '{"id":"web"}'
es 'Un aviso lo recupera' online "$(jq -r .status "$tmp/cuerpo")"
maquina heartbeat '{"id":"web","info":{"z":1,"a":{"b/c":"3 / 5"},"filas":[{"x":1}]}}'
responde 'Aviso con datos libres' 200
maquina heartbeat '{"id":"web"}'
admin GET /services/lira/web
es 'Se guardan en su orden y omitirlos los conserva' '{"z":1,"a":{"b/c":"3 / 5"},"filas":[{"x":1}]}' "$(jq -c .info "$tmp/cuerpo")"
admin GET '/services/lira/web/history?field=/a/b~1c'
es 'Historial de un dato' '3 / 5' "$(jq -r '.points[0].value' "$tmp/cuerpo")"
admin GET /services/lira/web/history
responde 'Historial sin decir de qué' '422 validation'
printf '<svg xmlns="http://www.w3.org/2000/svg"/>' >"$tmp/logo.svg"
es 'Enviar la imagen como dice la guía' 204 "$(SIURELL_TOKEN=$clave_lira SIURELL_URL=$base sh -c "cd '$tmp'
	$(sed -n '/^## Image/,/^## Report/p' "$raiz/docs/registration.md" | sed -n '/^```sh$/,/^```$/p' |
	sed '/^```/d; /siurell.env/d; s/jellyfin/web/')")"
admin GET /services/lira/web
es 'El servicio dice qué imagen tiene' string "$(jq -r '.image | type' "$tmp/cuerpo")"
admin GET /services/lira/web/icon
es 'La imagen llega igual' "200 $(cat "$tmp/logo.svg")" "$codigo $(cat "$tmp/cuerpo")"
maquina heartbeat '{"id":"web","info":[1]}'
responde 'Los datos tienen que ser un objeto' '400 invalid_payload'
maquina heartbeat "{\"id\":\"web\",\"info\":{\"x\":\"$(printf '%09000d' 0)\"}}"
responde 'Demasiados datos' '422 validation'
sed -n '/^```python$/,/^```$/p' "$raiz/docs/registration.md" | sed '/^```/d' >"$tmp/ejemplo.py"
es 'El ejemplo de la guía no se queja' '' "$(SIURELL_URL=$base SIURELL_TOKEN=$clave_lira python3 "$tmp/ejemplo.py" 2>&1)"
admin GET /services/lira/crawler
es 'El ejemplo de la guía registra y avisa' 'online null 12840' "$(jq -r '"\(.status) \(.url) \(.info.Matches)"' "$tmp/cuerpo")"
pide GET /install.sh
contiene 'El instalador es un script' '#!/bin/sh' "$(head -n 1 "$tmp/cuerpo")"
pide GET /agent.sh
responde 'Script de la máquina' 200
cp "$tmp/cuerpo" "$tmp/agent.sh"
maquina machine "$(sh "$tmp/agent.sh" --ver)"
responde 'El dashboard entiende lo que envía el script' 204
printf '#!/bin/sh\necho "{\\"GPU\\":\\"45%%\\"}"\n' >"$tmp/extra"
chmod +x "$tmp/extra"
SIURELL_URL=$base SIURELL_TOKEN=$clave_lira SIURELL_INTERVAL=1 SIURELL_EXTRA=$tmp/extra \
	timeout 4 sh "$tmp/agent.sh" >"$tmp/salida" 2>&1
es 'El script envía sin quejarse' '' "$(cat "$tmp/salida")"
admin GET /hosts/lira/machine
es 'La máquina está en línea y con todos sus núcleos' "true $(grep -c '^cpu[0-9]' /proc/stat) 45%" \
	"$(jq -r '"\(.online) \(.report.cores | length) \(.report.info.GPU)"' "$tmp/cuerpo")"
admin GET '/hosts/lira/history?field=/cpu&days=7'
es 'Historial resumido de una máquina' 'number array' "$(jq -r '"\(.step | type) \(.points | type)"' "$tmp/cuerpo")"
admin GET '/hosts/lira/history?field=/cpu&days=99'
responde 'Más días de los que se guardan' '422 validation'
SIURELL_URL=$base SIURELL_TOKEN=mala timeout 3 sh "$tmp/agent.sh" >"$tmp/salida" 2>&1
es 'El script cuenta por qué falla' 1 "$(grep -c 'invalid_token.*401$' "$tmp/salida")"
printf '[{"id":"busybox","version":"1.0"}]' >"$tmp/componentes.json"
admin GET /components
es 'Versiones de lo que lleva' '1.0 true true' "$(jq -r '[(.components[] | select(.id == "busybox") | .version), any(.components[]; .id == "sqlite"), any(.components[]; .group == "library")] | map(tostring) | join(" ")' "$tmp/cuerpo")"
admin GET /update
es 'Versión instalada, sin preguntar todavía' 'string null false' "$(jq -r '"\(.version | type) \(.latest) \(.failed)"' "$tmp/cuerpo")"
mkdir "$tmp/bin"
cat >"$tmp/bin/docker" <<FIN
#!/bin/sh
printf 'cine\\tjellyfin:10\\tUp 3 days\\t0.0.0.0:$puerto->80/tcp, [::]:$puerto->80/tcp\\tPelis\\t\\t\\t\\tOcio\\n'
printf 'cola "x"\\tredis\\tUp 1 hour (unhealthy)\\t127.0.0.1:6379->6379/tcp\\n'
FIN
printf '#!/bin/sh\necho "minero.service loaded active running Mina cosas"\necho "ssh.service loaded active running SSH"\n' >"$tmp/bin/systemctl"
# Al terminar la primera vuelta el script se pone a esperar: ahí se para, tarde lo que tarde el equipo.
printf '#!/bin/sh\nkill -PIPE "$PPID"\n' >"$tmp/bin/sleep"
chmod +x "$tmp/bin/docker" "$tmp/bin/systemctl" "$tmp/bin/sleep"
encuentra() {
	PATH=$tmp/bin:$PATH SIURELL_URL=$base SIURELL_TOKEN=$clave_lira timeout 60 sh "$tmp/agent.sh" --services >"$tmp/salida" 2>&1
	es "El script $1 sin quejarse" '' "$(cat "$tmp/salida")"
}
encuentra 'dice lo que hay en marcha'
admin GET /found
es 'Sin lo que trae el sistema' "cine cola \"x\" minero" "$(jq -r '[.[].name] | sort | join(" ")' "$tmp/cuerpo" | sed 's/  */ /g')"
admin POST /found/add '{"host_id":"lira","key":"docker/cine"}'
responde 'Añadir uno' 201
es 'Ya funciona' online "$(jq -r .status "$tmp/cuerpo")"
es 'Con el nombre y el grupo de sus etiquetas' 'Pelis Ocio' "$(jq -r '.name + " " + .section' "$tmp/cuerpo")"
admin PATCH /services/lira/cine "{\"url\":\"$base/healthz\"}"
encuentra 'mide lo que tardan'
admin GET /services/lira/cine/latency
es 'Tiempo de respuesta' true "$(jq '.points[0].value | test("^[0-9]+ ms$")' "$tmp/cuerpo")"
admin DELETE /services/lira/cine
encuentra 'repite lo borrado'
admin GET /found
es 'Lo borrado no se vuelve a proponer' true "$(jq '.[] | select(.name == "cine") | .ignored' "$tmp/cuerpo")"
admin DELETE /services/lira/web
responde 'Borrar un servicio que se registra solo' 204
maquina register '{"id":"web","name":"Web"}'
es 'No vuelve, y su script no falla' '200 true' "$codigo $(jq -r .ignored "$tmp/cuerpo")"
maquina heartbeat '{"id":"web"}'
es 'Sus avisos tampoco' '200 true' "$codigo $(jq -r .ignored "$tmp/cuerpo")"
admin GET /services/lira/web
responde 'Sigue borrado' '404 not_found'
admin GET /forgotten
es 'Se sabe que lo sigue enviando' 'web string' "$(jq -r '.[0] | "\(.id) \(.last_seen | type)"' "$tmp/cuerpo")"
admin DELETE /forgotten/lira/web
responde 'Dejarlo volver' 204
maquina register '{"id":"web","name":"Web"}'
responde 'Ahora sí vuelve' 201
admin DELETE "/tokens/$id_lira"
responde 'Revocar la clave' 204
maquina heartbeat '{"id":"web"}'
responde 'Clave revocada' '401 invalid_token'
pide GET /registration.md
responde 'Instrucciones públicas' 200

seccion 'Actividad y GitHub'
admin GET /events
# La máquina de antes ya no envía: en un equipo lento da tiempo a que se avise de ello.
es 'Sin problemas' '200 []' "$codigo $(jq -c 'map(select(.kind != "login")) | map(select(.kind != "machine" or .detail != "No signal"))' "$tmp/cuerpo")"
admin PUT /discord '{"webhook":"https://example.com/api/webhooks/1/a"}'
responde 'Solo webhooks de Discord' '422 validation'
admin POST /discord/test '{}'
responde 'Probar sin webhook' '422 validation'
admin GET /discord
es 'Avisos apagados' '{"configured":false,"error":null,"muted":[]}' "$(jq -c . "$tmp/cuerpo")"
admin PUT /discord/muted '{"muted":["build"]}'
responde 'Elegir de qué no se avisa' 204
admin POST /repositories '{"repository":"https://gitlab.com/a/b"}'
responde 'Solo repositorios de GitHub' '422 validation'
admin GET /repositories
es 'No se sigue ninguno' '200 []' "$codigo $(jq -c . "$tmp/cuerpo")"
admin DELETE /repositories/a/b
responde 'Quitar uno que no se sigue' '404 not_found'

seccion 'Inicio y copia de seguridad'
admin GET /today
es 'Sin ciudad' null "$(jq -r .place "$tmp/cuerpo")"
admin PUT /weather '{"name":"Nada","latitude":91,"longitude":0}'
responde 'Una ciudad fuera de la Tierra' '422 validation'
admin PUT /holidays '{"country":"XX","calendar":"ftp://x"}'
responde 'Festivos de una dirección que no es web' '422 validation'
admin PUT /holidays '{"region":"ES-IB","calendar":"http://127.0.0.1:1/x.ics"}'
es 'Un calendario que no contesta se guarda y se dice' '0 There is no calendar at that address.' "$(jq -r '"\(.days) \(.error)"' "$tmp/cuerpo")"
admin GET /holidays
es 'Sin país no hay región' 'null' "$(jq -r .region "$tmp/cuerpo")"
admin PUT /holidays '{}'
responde 'Quitar los festivos' 200
admin PUT /preferences '{"theme":"game","accent":"#e0a020","panels":{"game":[{"id":1,"kind":"clock","x":0,"y":0,"w":5,"h":2}]}}'
responde 'Guardar el aspecto' 204
admin GET /preferences
es 'El aspecto se conserva' 'game 1 null' "$(jq -r '"\(.theme) \(.panels.game | length) \(.wallpaper)"' "$tmp/cuerpo")"
admin PUT /preferences '{"panels":{"game":[{"id":1,"kind":"clock","x":23,"y":0,"w":5,"h":2}]}}'
responde 'Un panel fuera de Home' '422 validation'
admin PUT /preferences '{"theme":"paper","own":4,"themes":[{"id":4,"name":"Mío","base":"paper","style":{"light":{"bg":"#dcebf0"},"shapes":{"card":{"radius":8}}},"css":".card{color:red}"}]}'
responde 'Guardar un tema propio' 204
admin GET /preferences
es 'El tema propio se conserva' '4 Mío #dcebf0 8 .card{color:red}' "$(jq -r '"\(.own) \(.themes[0] | "\(.name) \(.style.light.bg) \(.style.shapes.card.radius) \(.css)")"' "$tmp/cuerpo")"
admin PUT /preferences '{"theme":"game","own":4,"themes":[{"id":4,"name":"Mío","base":"paper"}]}'
responde 'Un tema propio sobre otro que no es el suyo' '422 validation'
admin PUT /preferences '{"themes":[{"id":4,"name":"Mío","base":"paper","style":{"light":{"bg":"url(//malo.example)"}}}]}'
responde 'Un color que no lo es' '422 validation'
admin GET /wallpaper
responde 'Sin imagen de fondo' '404 not_found'
admin POST /calendar/events '{"title":"Cena","start":"2026-12-31T21:00","end":"2026-12-31T23:00","repeat":"weekly","zone":"Europe/Madrid"}'
responde 'Añadir un evento' 201
admin GET '/calendar?from=1798675200&to=1799280000'
es 'Sale en su semana' 'Cena 1798747200 true' "$(jq -r '.[0] | "\(.title) \(.start) \(.repeats)"' "$tmp/cuerpo")"
admin GET /calendar.ics
responde 'Exportar el calendario' 200
cp "$tmp/cuerpo" "$tmp/calendario.ics"
importa() {
	pide PUT "/api/v1/calendar.ics?zone=Europe/Madrid" -b "$jar" -H "X-CSRF-Token: $csrf" -H 'Content-Type: application/octet-stream' --data-binary "@$1"
}
importa "$tmp/calendario.ics"
es 'Importar lo mismo no repite nada' '{"added":0,"updated":1}' "$(jq -c . "$tmp/cuerpo")"
importa "$tmp/log"
responde 'Importar cualquier archivo' '422 validation'
admin DELETE /calendar/events/1
responde 'Borrar el evento' 204
importa "$tmp/calendario.ics"
es 'Vuelve del archivo' '{"added":1,"updated":0}' "$(jq -c . "$tmp/cuerpo")"
pide GET /api/v1/backup
responde 'La copia pide sesión' '401 unauthorized'
admin GET /backup
responde 'Descargar la copia' 200
cp "$tmp/cuerpo" "$tmp/copia.db"
es 'Es una base de SQLite' 'SQLite format 3' "$(head -c 15 "$tmp/copia.db")"
admin GET /hosts
antes=$(jq length "$tmp/cuerpo")
admin POST /hosts '{"name":"Después de la copia"}'
responde 'Una máquina más' 201
sube() {
	pide PUT /api/v1/backup -b "$jar" -H "X-CSRF-Token: $csrf" -H 'Content-Type: application/octet-stream' --data-binary "@$1"
}
sube "$tmp/log"
responde 'Restaurar cualquier archivo' '422 validation'
es 'No deja restos' 1 "$(find "$tmp/datos" -name '*.db' | wc -l)"
sube "$tmp/copia.db"
responde 'Restaurar la copia' 204
wait "$pid"
arranca
admin GET /hosts
responde 'Las sesiones se cierran' '401 unauthorized'
entra "$tmp/a" "$clave1"
admin GET /hosts
es 'Vuelve lo que había' "$antes" "$(jq length "$tmp/cuerpo")"

seccion 'Límite de intentos'
intentos=0
while [ "$intentos" -lt 20 ]; do
	intentos=$((intentos + 1))
	entra "$tmp/b" 'no es la contraseña'
	[ "$codigo" = 401 ] || break
done
responde 'Fallar muchas veces seguidas' '429 rate_limited'

seccion 'Permisos de la base de datos'
es 'Archivos que otros pueden abrir' 0 "$(find "$tmp/datos" -name 'dashboard.db*' -perm /077 | wc -l)"

if grep -q '^internal error' "$tmp/log"; then
	printf '\nErrores internos del servidor:\n'
	grep '^internal error' "$tmp/log"
fi
# El detalle de los errores 500 solo lo sabe el servidor.
if [ "$fallos" -gt 0 ]; then
	grep 'internal error' "$tmp/log" | sort | uniq -c | while read -r linea; do
		printf 'Log del servidor: %s\n' "$linea"
		[ -z "${GITHUB_ACTIONS:-}" ] || printf '::error title=Server log::%s\n' "$linea"
	done
fi
printf '\n%s comprobaciones, %s fallos\n' "$total" "$fallos"
[ "$fallos" -eq 0 ]
