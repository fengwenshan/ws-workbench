<script setup lang="ts">
import { computed, nextTick, reactive, ref, watch } from 'vue'
import { Form, Input, Modal, message } from 'ant-design-vue'
import type { FormInstance } from 'ant-design-vue'
import { saveOaAccount, type OaAccount } from '@/api/oa'

const props = defineProps<{
  open: boolean
  account: OaAccount | null
}>()

const emit = defineEmits<{
  close: []
  saved: [accounts: OaAccount[]]
}>()

const formRef = ref<FormInstance>()
const saving = ref(false)
const form = reactive({
  username: '',
  password: '',
  label: '',
})

const title = computed(() => (props.account ? '编辑账号' : '添加账号'))

const passwordRules = computed(() =>
  props.account
    ? []
    : [{ required: true, message: '请输入密码', trigger: 'blur' as const }],
)

function reset() {
  form.username = props.account?.username ?? ''
  form.password = ''
  form.label = props.account?.label ?? ''
  void nextTick(() => formRef.value?.clearValidate())
}

watch(
  () => [props.open, props.account] as const,
  ([open]) => {
    if (open) reset()
  },
)

async function submit() {
  try {
    await formRef.value?.validate()
  } catch {
    return
  }
  saving.value = true
  try {
    const accounts = await saveOaAccount({
      id: props.account?.id,
      username: form.username.trim(),
      password: form.password || undefined,
      label: form.label.trim() || undefined,
    })
    emit('saved', accounts)
    message.success(props.account ? '账号已保存' : '账号已添加')
    emit('close')
  } catch (err) {
    message.error(`保存失败: ${err}`)
  } finally {
    saving.value = false
  }
}
</script>

<template>
  <Modal
    :open="open"
    :title="title"
    :width="440"
    :mask-closable="false"
    ok-text="保存"
    cancel-text="取消"
    :confirm-loading="saving"
    @ok="submit"
    @cancel="emit('close')"
  >
    <Form ref="formRef" :model="form" layout="vertical" autocomplete="off">
      <Form.Item
        name="username"
        label="账号"
        :rules="[{ required: true, message: '请输入账号', trigger: 'blur' }]"
      >
        <Input v-model:value="form.username" placeholder="OA 账号" autocomplete="off" />
      </Form.Item>
      <Form.Item name="password" label="密码" :rules="passwordRules">
        <Input.Password
          v-model:value="form.password"
          :placeholder="account ? '留空则不修改' : 'OA 密码'"
          autocomplete="off"
        />
      </Form.Item>
      <Form.Item name="label" label="备注">
        <Input v-model:value="form.label" placeholder="可不填" />
      </Form.Item>
    </Form>
  </Modal>
</template>
