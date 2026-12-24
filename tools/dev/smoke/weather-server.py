# A stand-in for Open-Meteo: the weather is picked by the latitude asked for.
import datetime as dt
import json
import math
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlparse

# latitude: code, cloud %, mm in the hour
SKIES = {-23: (0, 5, 0), -22: (0, 8, 0), -21: (63, 95, 4), -20: (73, 90, 1),
         -19: (95, 100, 9), -18: (45, 70, 0)}
NAMES = ["Clearwater", "Nightfall", "Rainham", "Snowdon", "Stormont", "Foggia"]


def noon_longitude():
    now = dt.datetime.now(dt.timezone.utc)
    return ((12 - now.hour - now.minute / 60) * 15 + 180) % 360 - 180


def places():
    day = noon_longitude()
    night = (day + 360) % 360 - 180
    return [{"name": n, "admin1": "Test Region", "country": "Testland",
             "latitude": -23 + i, "longitude": round(night if i == 1 else day, 2)}
            for i, n in enumerate(NAMES)]


def forecast(lat, lon):
    code, cloud, mm = SKIES.get(round(lat), (2, 40, 0))
    offset = round(lon / 15) * 3600
    local = dt.datetime.now(dt.timezone.utc) + dt.timedelta(seconds=offset)
    local = local.replace(minute=0, second=0, microsecond=0)
    hours = [local + dt.timedelta(hours=i) for i in range(24)]
    days = [local.date() + dt.timedelta(days=i) for i in range(10)]
    temp = -3 if code == 73 else 24
    wave = [round(temp + 5 * math.sin((h.hour - 8) / 24 * 2 * math.pi), 1) for h in hours]
    kinds = [code, code, 2, 3, 61, 80, 1, 0, 95, 45]
    return {
        "utc_offset_seconds": offset,
        "current": {"temperature_2m": temp, "apparent_temperature": temp + 2,
                    "relative_humidity_2m": 68, "weather_code": code,
                    "is_day": int(6 <= (dt.datetime.now(dt.timezone.utc).hour + offset // 3600) % 24 < 18),
                    "wind_speed_10m": 18, "wind_direction_10m": 90,
                    "precipitation": mm, "cloud_cover": cloud},
        "hourly": {"time": [h.strftime("%Y-%m-%dT%H:%M") for h in hours],
                   "temperature_2m": wave,
                   "weather_code": [code] * 6 + [2] * 6 + [3] * 6 + [61] * 6,
                   "is_day": [int(6 <= h.hour < 18) for h in hours],
                   "precipitation_probability": [(i * 7 + 10) % 90 for i in range(24)],
                   "wind_speed_10m": [10 + (i % 9) * 2 for i in range(24)],
                   "cloud_cover": [cloud] * 6 + [40] * 6 + [95] * 12,
                   "precipitation": [mm] * 6 + [0] * 12 + [1] * 6},
        "daily": {"time": [d.isoformat() for d in days], "weather_code": kinds,
                  "temperature_2m_max": [temp + 5 + (i * 3) % 5 for i in range(10)],
                  "temperature_2m_min": [temp - 6 + i % 4 for i in range(10)],
                  "precipitation_probability_max": [80, 40, 10, 0, 90, 70, 5, 0, 95, 20],
                  "precipitation_sum": [mm * 3, 1, 0, 0, 6, 4, 0, 0, 12, 0],
                  "wind_speed_10m_max": [22] * 10, "uv_index_max": [7] * 10,
                  "sunrise": [d.isoformat() + "T06:12" for d in days],
                  "sunset": [d.isoformat() + "T18:34" for d in days]},
    }


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        url = urlparse(self.path)
        q = parse_qs(url.query)
        if url.path == "/v1/search":
            body = {"results": places()[:3]}
        else:
            body = forecast(float(q["latitude"][0]), float(q["longitude"][0]))
        data = json.dumps(body).encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, fmt, *args):
        print(self.path, flush=True)


if sys.argv[1] == "settings":
    # A settings file with all six places.
    chosen = places()
    def table(p, head):
        name = f'{p["name"]}, Test Region, Testland'
        return (f'[{head}]\nname = "{name}"\nlatitude = {p["latitude"]}\n'
                f'longitude = {p["longitude"]}\n')
    print(table(chosen[0], "weather.city"))
    for p in chosen[1:]:
        print(table(p, "[weather.places]"))
else:
    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    with open(sys.argv[1], "w") as f:
        f.write(str(server.server_port))
    server.serve_forever()
