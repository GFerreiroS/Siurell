# Using the API

Everything the web app does goes through the API. The full reference is [openapi.yaml](openapi.yaml), which your
dashboard also serves at `/openapi.yaml`, and **Settings → API** lists every route. These examples need `jq` and curl
7.82 or later.

A machine or a program that only reports doesn't need any of this: see [registration.md](registration.md).

## Sign in

The password is asked for without showing it. The session cookie is kept in a file and the CSRF token in a variable:

```sh
api=http://dashboard.example:8080/api/v1
printf 'Password: '; stty -echo; read -r password; stty echo; echo
csrf=$(jq -n --arg password "$password" '{$password}' |
  curl -sS -c cookies.txt --json @- "$api/login" | jq -r .csrf_token)
```

If `$csrf` is `null`, it couldn't sign in.

Reading only needs the cookie. Anything that changes something also needs the token, so it is handy to have a function
with both:

```sh
call() {
  method=$1 route=$2
  shift 2
  curl -sS -w '\n' -b cookies.txt -H "X-CSRF-Token: $csrf" -X "$method" "$api$route" "$@"
}
```

## Read

`/overview` returns machines and services at once, archived ones included.

```sh
call GET /overview | jq
call GET /hosts | jq
call GET /services | jq -r '.[] | "\(.host_id)/\(.id): \(.alias // .name)"'
```

## Create

```sh
call POST /hosts --json '{"name":"Orion","address":"192.0.2.10","tags":["home"]}'
call POST /hosts --json '{"name":"Vega"}'
call POST /services --json '{"host_id":"orion","name":"Radio Store","url":"https://radio.example.com"}'
```

The identifier comes from the name: `orion`, `vega` and `radio-store`. To choose another one, send `id`. The route of a
service starts with its machine: `/services/orion/radio-store`.

## Change

A field left out keeps its value and `null` clears it. Here the first command sets an alias and a description, without
touching the address, and the second one removes only the alias:

```sh
call PATCH /services/orion/radio-store --json '{"alias":"Store","description":"Apps for home"}'
call PATCH /services/orion/radio-store --json '{"alias":null}'
```

## Move and archive

Moving a service changes its route. To bring back an archived one, send `false`.

```sh
call PATCH /services/orion/radio-store --json '{"host_id":"vega"}'
call PATCH /services/vega/radio-store --json '{"archived":true}'
```

## Delete

A machine with services can't be deleted, even if they are archived: it answers 409.

```sh
call DELETE /services/vega/radio-store
call DELETE /hosts/vega
```

## Download a backup

```sh
curl -sS -b cookies.txt -o "siurell-$(date +%F).db" "$api/backup"
```

## Sign out

```sh
call POST /logout
rm cookies.txt
```

## Errors

```json
{"error":{"code":"unauthorized","message":"Sign in to continue."}}
```

| Status | `code` | When |
|---|---|---|
| 400 | `invalid_payload` | The JSON is malformed or has an unknown field |
| 401 | `unauthorized` | There is no session or it has expired |
| 401 | `invalid_password` | The password isn't right when signing in |
| 403 | `invalid_csrf` | The CSRF token is missing or isn't the one of the session. `GET /session` gives the current one |
| 403 | `forbidden` | The request comes from another website or, when changing the password, the current one isn't right |
| 404 | `not_found` | It doesn't exist |
| 408 | `timeout` | The body didn't arrive whole in 10 seconds |
| 409 | `conflict` | Repeated identifier, machine with services, or no password yet |
| 413 | `too_large` | The body is over 16 KiB |
| 422 | `validation` | A value isn't valid, such as an address that isn't http or https |
| 429 | `rate_limited` | Too many password attempts. `Retry-After` says how many seconds to wait |
