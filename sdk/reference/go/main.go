// Acumen 3.0 跨语言协议参考插件（Go 标准库，无 Rust 依赖）。
// 帧协议：4 字节大端长度 + UTF-8 JSON；握手、并发请求/响应、取消、事件、日志、
// 后台任务、双向服务调用与权限拒绝。
package main

import (
	"bufio"
	"bytes"
	"encoding/binary"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"strings"
	"sync"
	"sync/atomic"
	"time"
)

const (
	pluginID = "goref"
	feature  = pluginID
	maxFrame = 1 << 20
)

var pluginVersion = func() string {
	if v := os.Getenv("ACUMEN2_PACKAGE_VERSION"); v != "" {
		return v
	}
	return "3.0.0"
}()

var (
	writeMu    sync.Mutex
	out        = bufio.NewWriter(os.Stdout)
	pendMu     sync.Mutex
	pending    = map[uint64]chan rpcResult{}
	nextRPC    uint64 = 1
	inflightMu sync.Mutex
	inflight   = map[uint64]*atomic.Bool{}
	generation int
	permissions []string
)

type rpcResult struct {
	Value any
	Err   error
}

type RpcError struct {
	Code      string
	Message   string
	Retryable bool
}

func (e *RpcError) Error() string { return e.Code + ": " + e.Message }

func writeFrame(frame map[string]any) error {
	data, err := json.Marshal(frame)
	if err != nil {
		return err
	}
	if len(data) > maxFrame {
		return errors.New("frame too large")
	}
	writeMu.Lock()
	defer writeMu.Unlock()
	var head [4]byte
	binary.BigEndian.PutUint32(head[:], uint32(len(data)))
	if _, err := out.Write(head[:]); err != nil {
		return err
	}
	if _, err := out.Write(data); err != nil {
		return err
	}
	return out.Flush()
}

func readFrame(r *bufio.Reader) (map[string]any, error) {
	var head [4]byte
	if _, err := io.ReadFull(r, head[:]); err != nil {
		return nil, err
	}
	n := binary.BigEndian.Uint32(head[:])
	if n > maxFrame {
		return nil, fmt.Errorf("frame too large: %d", n)
	}
	buf := make([]byte, n)
	if _, err := io.ReadFull(r, buf); err != nil {
		return nil, err
	}
	var frame map[string]any
	dec := json.NewDecoder(bytes.NewReader(buf))
	if err := dec.Decode(&frame); err != nil {
		return nil, err
	}
	return frame, nil
}

func idNumber(v any) uint64 {
	switch x := v.(type) {
	case float64:
		if x < 0 {
			return 0
		}
		return uint64(x)
	case int:
		return uint64(x)
	case uint64:
		return x
	}
	return 0
}

func hostRequest(method string, params map[string]any, timeout time.Duration) (any, error) {
	pendMu.Lock()
	rid := nextRPC
	nextRPC++
	ch := make(chan rpcResult, 1)
	pending[rid] = ch
	pendMu.Unlock()
	frame := map[string]any{"type": "request", "id": rid, "method": method, "params": params, "deadline_ms": int(timeout / time.Millisecond)}
	if err := writeFrame(frame); err != nil {
		pendMu.Lock()
		delete(pending, rid)
		pendMu.Unlock()
		return nil, err
	}
	select {
	case res := <-ch:
		return res.Value, res.Err
	case <-time.After(timeout):
		pendMu.Lock()
		delete(pending, rid)
		pendMu.Unlock()
		return nil, &RpcError{Code: "timeout", Message: method, Retryable: true}
	}
}

func hostCall(token, method string, params map[string]any, timeout time.Duration) (any, error) {
	body := map[string]any{}
	for k, v := range params {
		body[k] = v
	}
	if token != "" {
		body["token"] = token
	}
	return hostRequest(method, body, timeout)
}

func logLine(level, message string) {
	_ = writeFrame(map[string]any{"type": "log", "level": level, "message": message})
}

func cancelled(rid uint64) bool {
	inflightMu.Lock()
	defer inflightMu.Unlock()
	if f, ok := inflight[rid]; ok {
		return f.Load()
	}
	return false
}

func replyText(token, text string, replyTo string, opID string) error {
	params := map[string]any{"text": text}
	if replyTo != "" {
		params["reply_to"] = replyTo
	}
	if opID != "" {
		params["op_id"] = opID
	}
	_, err := hostCall(token, "send_message", params, 20*time.Second)
	return err
}

func str(v any) string {
	if s, ok := v.(string); ok {
		return s
	}
	return ""
}

func handleEvent(rid uint64, token string, event map[string]any) map[string]any {
	cmd, _ := event["command"].(map[string]any)
	if cmd == nil || str(cmd["name"]) != pluginID {
		return map[string]any{"action": "continue", "rewrite_text": nil}
	}
	args := strings.TrimSpace(str(cmd["args"]))
	parts := strings.SplitN(args, " ", 2)
	sub := "help"
	rest := ""
	if len(parts) > 0 && parts[0] != "" {
		sub = parts[0]
	}
	if len(parts) > 1 {
		rest = strings.TrimSpace(parts[1])
	}
	msgID := str(event["message_id"])
	switch sub {
	case "echo":
		_ = replyText(token, rest, msgID, "")
	case "slow":
		bits := strings.SplitN(rest, " ", 2)
		ms := 200
		if len(bits) > 0 {
			fmt.Sscanf(bits[0], "%d", &ms)
		}
		tag := "slow"
		if len(bits) > 1 {
			tag = strings.TrimSpace(bits[1])
		}
		job, err := hostCall(token, "job_submit", map[string]any{
			"kind": "delayed", "payload": map[string]any{"ms": ms, "tag": tag, "reply_to": msgID},
			"deadline_ms": 60000, "max_attempts": 1, "priority": 1, "op_key": feature + ":" + tag,
		}, 20*time.Second)
		if err != nil {
			_ = replyText(token, "JOBERR:"+err.Error(), msgID, "")
		} else if m, ok := job.(map[string]any); ok {
			_ = replyText(token, fmt.Sprintf("ACCEPTED:%s:%s", tag, str(m["job_id"])), msgID, "")
		}
	case "pinghost":
		result, err := hostCall(token, "service_call", map[string]any{"service": "pyref", "method": "ping", "params": map[string]any{"from": feature}}, 20*time.Second)
		if err != nil {
			_ = replyText(token, "SERVICE_ERR:"+err.Error(), msgID, "")
		} else {
			data, _ := json.Marshal(result)
			_ = replyText(token, "SERVICE:"+string(data), msgID, "")
		}
	case "cross":
		_, err := hostCall(token, "send_message", map[string]any{"channel_id": "other-group", "text": "CROSS-SHOULD-NOT-SEND"}, 20*time.Second)
		if err == nil {
			_ = replyText(token, "CROSS:unexpected_success", msgID, "")
		} else if re, ok := err.(*RpcError); ok {
			_ = replyText(token, "CROSS:"+re.Code, msgID, "")
		} else {
			_ = replyText(token, "CROSS:"+err.Error(), msgID, "")
		}
	case "denied":
		_, err := hostCall(token, "http_get", map[string]any{"url": "https://example.com", "max_bytes": 10}, 10*time.Second)
		if err == nil {
			_ = replyText(token, "DENIED:unexpected_success", msgID, "")
		} else if re, ok := err.(*RpcError); ok {
			_ = replyText(token, "DENIED:"+re.Code, msgID, "")
		} else {
			_ = replyText(token, "DENIED:"+err.Error(), msgID, "")
		}
	case "crash":
		logLine("error", "crashing on request")
		os.Exit(7)
	case "dupjob":
		a, _ := hostCall(token, "job_submit", map[string]any{"kind": "delayed", "payload": map[string]any{"ms": 5, "tag": "dup"}, "dedupe_key": "dup-key", "max_attempts": 1}, 20*time.Second)
		b, _ := hostCall(token, "job_submit", map[string]any{"kind": "delayed", "payload": map[string]any{"ms": 5, "tag": "dup"}, "dedupe_key": "dup-key", "max_attempts": 1}, 20*time.Second)
		idA, idB := "", ""
		if m, ok := a.(map[string]any); ok {
			idA = str(m["job_id"])
		}
		if m, ok := b.(map[string]any); ok {
			idB = str(m["job_id"])
		}
		_ = replyText(token, fmt.Sprintf("DUP:%s:%s", idA, idB), msgID, "")
	case "flood":
		count := 12
		fmt.Sscanf(rest, "%d", &count)
		okN, overloaded := 0, 0
		for i := 0; i < count; i++ {
			_, err := hostCall(token, "job_submit", map[string]any{
				"kind": "delayed", "payload": map[string]any{"ms": 500, "tag": fmt.Sprintf("f%d", i)},
				"op_key": fmt.Sprintf("%s:flood:%d", feature, i), "max_attempts": 1,
			}, 20*time.Second)
			if err == nil {
				okN++
			} else if re, ok := err.(*RpcError); ok && re.Code == "overloaded" {
				overloaded++
			} else {
				logLine("error", "flood job error: "+err.Error())
			}
		}
		_ = replyText(token, fmt.Sprintf("FLOOD:ok=%d,overloaded=%d", okN, overloaded), msgID, "")
	default:
		_ = replyText(token, "GOREF: echo|slow|pinghost|cross|denied|crash|dupjob|flood", msgID, "")
	}
	return map[string]any{"action": "consume", "rewrite_text": nil}
}

func handleJob(rid uint64, token string, job map[string]any) (any, *RpcError) {
	payload, _ := job["payload"].(map[string]any)
	if payload == nil {
		payload = map[string]any{}
	}
	ms := 100
	if f, ok := payload["ms"].(float64); ok {
		ms = int(f)
	}
	tag := str(payload["tag"])
	if tag == "" {
		tag = "job"
	}
	deadline := time.Now().Add(time.Duration(ms) * time.Millisecond)
	for time.Now().Before(deadline) {
		if cancelled(rid) {
			return nil, &RpcError{Code: "cancelled", Message: "job cancelled"}
		}
		wait := time.Until(deadline)
		if wait > 30*time.Millisecond {
			wait = 30 * time.Millisecond
		}
		if wait > 0 {
			time.Sleep(wait)
		}
	}
	if cancelled(rid) {
		return nil, &RpcError{Code: "cancelled", Message: "job cancelled"}
	}
	replyTo := str(payload["reply_to"])
	_, err := hostCall(token, "send_message", map[string]any{
		"text": fmt.Sprintf("JOB:%s:%s", tag, str(job["id"])),
		"reply_to": replyTo,
		"op_id": fmt.Sprintf("%s:job:%s", feature, str(job["id"])),
	}, 20*time.Second)
	if err != nil {
		if re, ok := err.(*RpcError); ok {
			if re.Code == "send_unknown" {
				return map[string]any{"tag": tag, "delivery": "unknown"}, nil
			}
			if re.Code == "job_cancelled" || re.Code == "job_expired" || re.Code == "stale_token" {
				return nil, &RpcError{Code: "cancelled", Message: re.Message}
			}
			return nil, &RpcError{Code: "send_failed", Message: re.Message, Retryable: true}
		}
		return nil, &RpcError{Code: "send_failed", Message: err.Error(), Retryable: true}
	}
	return map[string]any{"tag": tag, "job_id": str(job["id"])}, nil
}

func respond(rid uint64, result any, rerr *RpcError) {
	frame := map[string]any{"type": "response", "id": rid, "ok": rerr == nil}
	if rerr == nil {
		frame["result"] = result
	} else {
		frame["error"] = map[string]any{"code": rerr.Code, "message": rerr.Message, "retryable": rerr.Retryable}
	}
	_ = writeFrame(frame)
}

func handleRequest(rid uint64, method string, params map[string]any, flag *atomic.Bool) {
	defer func() {
		inflightMu.Lock()
		delete(inflight, rid)
		inflightMu.Unlock()
	}()
	token := str(params["token"])
	if token == "" {
		if ev, ok := params["event"].(map[string]any); ok {
			token = str(ev["token"])
		}
		if job, ok := params["job"].(map[string]any); ok && token == "" {
			token = str(job["token"])
		}
	}
	switch method {
	case "init":
		respond(rid, map[string]any{"ok": true}, nil)
	case "self_test":
		respond(rid, map[string]any{"ok": true, "plugin_id": pluginID, "pid": os.Getpid()}, nil)
	case "ping":
		respond(rid, map[string]any{"pong": true}, nil)
	case "config_update":
		respond(rid, map[string]any{"ok": true}, nil)
	case "shutdown":
		respond(rid, map[string]any{"ok": true}, nil)
		os.Exit(0)
	case "handle_event":
		event, _ := params["event"].(map[string]any)
		if event == nil {
			event = params
		}
		respond(rid, map[string]any{"result": handleEvent(rid, token, event)}, nil)
	case "handle_job":
		job, _ := params["job"].(map[string]any)
		if job == nil {
			job = params
		}
		result, rerr := handleJob(rid, token, job)
		if rerr != nil {
			respond(rid, nil, rerr)
		} else {
			respond(rid, map[string]any{"ok": true, "result": result}, nil)
		}
	case "service_call":
		service := str(params["service"])
		inner := str(params["method"])
		if service == pluginID && inner == "ping" {
			from := ""
			if p, ok := params["params"].(map[string]any); ok {
				from = str(p["from"])
			}
			respond(rid, map[string]any{"pong": pluginID, "from": from, "generation": generation}, nil)
		} else {
			respond(rid, map[string]any{"pong": feature}, nil)
		}
	case "panel_get":
		respond(rid, map[string]any{"title": "GOREF"}, nil)
	case "panel_action", "log":
		respond(rid, map[string]any{"ok": true}, nil)
	default:
		respond(rid, nil, &RpcError{Code: "unknown_method", Message: "unknown method " + method})
	}
}

func main() {
	reader := bufio.NewReader(os.Stdin)
	hello, err := readFrame(reader)
	if err != nil || hello == nil || str(hello["type"]) != "hello" {
		fmt.Fprintln(os.Stderr, "expected hello frame")
		os.Exit(1)
	}
	generation = int(idNumber(hello["generation"]))
	if perms, ok := hello["permissions"].([]any); ok {
		for _, p := range perms {
			permissions = append(permissions, str(p))
		}
	}
	ready := map[string]any{
		"type": "ready", "protocol": 2, "plugin_id": pluginID, "plugin_version": pluginVersion,
		"pid": os.Getpid(), "commands": []string{pluginID}, "subscriptions": []string{"pipeline:message.created"},
		"config_ok": true, "config_error": nil, "capabilities": []string{"events", "jobs"},
	}
	if err := writeFrame(ready); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	for {
		frame, err := readFrame(reader)
		if err != nil {
			return
		}
		kind := str(frame["type"])
		switch kind {
		case "request":
			rid := idNumber(frame["id"])
			method := str(frame["method"])
			params, _ := frame["params"].(map[string]any)
			if params == nil {
				params = map[string]any{}
			}
			flag := &atomic.Bool{}
			inflightMu.Lock()
			inflight[rid] = flag
			inflightMu.Unlock()
			go handleRequest(rid, method, params, flag)
		case "response":
			rid := idNumber(frame["id"])
			pendMu.Lock()
			ch, ok := pending[rid]
			delete(pending, rid)
			pendMu.Unlock()
			if ok {
				if frame["ok"] == true {
					ch <- rpcResult{Value: frame["result"]}
				} else {
					code, msg, retry := "error", "plugin error", false
					if e, ok := frame["error"].(map[string]any); ok {
						if c := str(e["code"]); c != "" {
							code = c
						}
						if m := str(e["message"]); m != "" {
							msg = m
						}
						if r, ok := e["retryable"].(bool); ok {
							retry = r
						}
					}
					ch <- rpcResult{Err: &RpcError{Code: code, Message: msg, Retryable: retry}}
				}
			}
		case "cancel":
			rid := idNumber(frame["id"])
			inflightMu.Lock()
			if f, ok := inflight[rid]; ok {
				f.Store(true)
			}
			inflightMu.Unlock()
		}
	}
}
