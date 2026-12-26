# The public demo: Siurell with made-up machines that report to it. See compose.yaml.
ARG SIURELL=ghcr.io/gferreiros/siurell
FROM ${SIURELL} AS siurell

FROM python:3.14-alpine
COPY scripts/demo.py /demo.py
# Once running it can't reach the internet.
RUN python3 /demo.py --fetch-icons /icons
COPY --from=siurell /usr/bin/siurell /usr/bin/siurell
COPY --from=siurell /usr/share/siurell/web /web
USER nobody
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s --start-period=60s CMD ["wget", "-qO", "/dev/null", "http://127.0.0.1:8080/healthz"]
ENTRYPOINT ["python3", "/demo.py", "--binary", "/usr/bin/siurell", "--web", "/web", "--icons", "/icons", "--port", "8080", "--public"]
CMD ["http://localhost:8080"]
