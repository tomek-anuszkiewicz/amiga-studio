FROM node:22.23.5-bookworm-slim@sha256:be979e5523c76fa4d5ca4ebd3099078f220aa47ec39c48ad5b5df9314debd6eb AS math
WORKDIR /assets
COPY book-to-markdown/package.json book-to-markdown/package-lock.json ./
RUN npm ci --ignore-scripts

FROM python:3.13.18-slim-bookworm@sha256:f0fa218d5b06f9b9235024fa061cde2cb141f726de52134471053d2d9b5324a3
ENV PYTHONUNBUFFERED=1 PYTHONDONTWRITEBYTECODE=1 PLAYWRIGHT_BROWSERS_PATH=/opt/playwright
WORKDIR /app
COPY book-to-markdown/requirements.txt tools/bootstrap/book-to-markdown/requirements.txt
COPY conversion/requirements.txt tools/bootstrap/conversion/requirements.txt
COPY pdf-to-markdown/requirements.txt tools/bootstrap/pdf-to-markdown/requirements.txt
RUN python -m pip install --no-cache-dir pip==26.3 \
    && python -m pip install --no-cache-dir -r tools/bootstrap/book-to-markdown/requirements.txt \
        -r tools/bootstrap/pdf-to-markdown/requirements.txt \
    && apt-get update \
    && apt-get install -y --no-install-recommends libatomic1 \
    && python -m playwright install --with-deps chromium \
    && rm -rf /var/lib/apt/lists/*
COPY book-to-markdown/book_review.py book-to-markdown/container-entrypoint.py tools/bootstrap/book-to-markdown/
COPY book-to-markdown/review/ tools/bootstrap/book-to-markdown/review/
COPY book-to-markdown/prompts/ tools/bootstrap/book-to-markdown/prompts/
COPY conversion/*.py tools/bootstrap/conversion/
COPY pdf-to-markdown/common/ tools/bootstrap/pdf-to-markdown/common/
COPY --from=math /assets/node_modules tools/bootstrap/book-to-markdown/node_modules
ENTRYPOINT ["python", "/app/tools/bootstrap/book-to-markdown/container-entrypoint.py"]
