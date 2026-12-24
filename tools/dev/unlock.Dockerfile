# The test image with a fingerprint service, for smoke/fingerprint.sh.
FROM nexusos-marks-test
RUN apt-get update && apt-get install -y --no-install-recommends libpam-fprintd fprintd && rm -rf /var/lib/apt/lists/*
