FROM python:3.12-slim
WORKDIR /opt/pbd
COPY gateway /opt/pbd/gateway
COPY experiment /opt/pbd/experiment
WORKDIR /opt/pbd/gateway
ENTRYPOINT ["python3", "submit_and_verify.py"]
